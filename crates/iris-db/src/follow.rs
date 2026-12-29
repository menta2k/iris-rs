//! Uses the current primary of up to three servers, and moves to another one after a switch
//! (specs 032 and 033). All repositories keep the one pool that this makes.

use std::str::FromStr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use iris_cluster::database::{confirmed, DatabasePeers, Known, PeerAnswer, Timelines};
use iris_cluster::switch::{DatabaseDecisions, Decisions};
use iris_core::database_state::{AutoSwitch, DatabaseServer, DatabaseState, ServerRole};
use iris_core::DomainError;
use sqlx::postgres::{PgConnectOptions, PgConnection, PgPoolOptions};
use sqlx::{ConnectOptions, Connection, PgPool};
use tokio::sync::watch;

/// A server that takes longer counts as gone.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const EVERY: Duration = Duration::from_secs(3);
/// How long a request waits for a connection. Without a primary there is none.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);
const LOG_WAITING_EVERY: u32 = 10;
/// With the automatic switch, a node stops using the database this long after it last asked more
/// than half of the nodes successfully. The others switch later than that, see `LOST_FOR`.
const USES_FOR: Duration = Duration::from_secs(14);

/// The timeline is the first part of the name of a WAL file. A standby gives none.
/// With `pg_catalog`, so that no function of a user can stand in for these.
pub(crate) const PROBE: &str = "SELECT \
    (SELECT system_identifier::pg_catalog.text FROM pg_catalog.pg_control_system()) AS system, \
    CASE WHEN NOT pg_catalog.pg_is_in_recovery() THEN (pg_catalog.concat('x', \
        pg_catalog.left(pg_catalog.pg_walfile_name(pg_catalog.pg_current_wal_lsn()), 8)) \
        ::pg_catalog.bit(32))::pg_catalog.int4 END AS timeline, \
    coalesce(pg_catalog.pg_wal_lsn_diff(CASE WHEN pg_catalog.pg_is_in_recovery() \
        THEN pg_catalog.pg_last_wal_replay_lsn() \
        ELSE pg_catalog.pg_current_wal_lsn() END, '0/0')::pg_catalog.int8, 0) AS position";

/// What a server says about itself.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Server {
    /// The same for all copies of a database.
    pub system: String,
    /// `None`: a standby.
    pub timeline: Option<i32>,
    /// The position in the WAL up to which it has the data.
    pub position: i64,
}

async fn ask(conn: &mut PgConnection) -> Result<Server, sqlx::Error> {
    sqlx::query_as(PROBE).fetch_one(conn).await
}

/// `None` if it does not answer in time.
pub async fn probe(options: &PgConnectOptions) -> Option<Server> {
    let answer = async {
        let mut conn = options.connect().await?;
        let server = ask(&mut conn).await?;
        // Waits for nothing that matters.
        let _ = conn.close().await;
        Ok::<_, sqlx::Error>(server)
    };
    match tokio::time::timeout(PROBE_TIMEOUT, answer).await {
        Ok(Ok(server)) => Some(server),
        Ok(Err(e)) => {
            tracing::debug!("{}: {e}", options.get_host());
            None
        }
        Err(_) => None,
    }
}

/// The timeline in the data of the server, see `switch::Servers::mark`.
async fn marked(options: &PgConnectOptions) -> Option<i32> {
    let answer = async {
        let mut conn = options.connect().await?;
        let sql = "SELECT timeline FROM iris_switch.primary_server";
        sqlx::query_scalar(sql).fetch_one(&mut conn).await
    };
    let answer: Result<i32, sqlx::Error> =
        tokio::time::timeout(PROBE_TIMEOUT, answer).await.ok()?;
    answer.ok()
}

/// A server with its address as it was configured.
#[derive(Debug, Clone)]
pub struct Host {
    pub address: String,
    pub options: PgConnectOptions,
}

/// The servers `hosts`, with the login and the database of `dsn`; its own host if there are none.
///
/// # Errors
/// Returns a validation error if `dsn` is not valid.
pub fn servers(dsn: &str, hosts: &[(String, u16)]) -> Result<Vec<Host>, DomainError> {
    let base = PgConnectOptions::from_str(dsn)
        .map_err(|e| DomainError::validation(format!("data.database.dsn: {e}")))?;
    if hosts.is_empty() {
        let address = format!("{}:{}", base.get_host(), base.get_port());
        return Ok(vec![Host {
            address,
            options: base,
        }]);
    }
    let of = |(host, port): &(String, u16)| {
        let shown = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        Host {
            address: shown,
            options: base.clone().host(host).port(*port),
        }
    };
    Ok(hosts.iter().map(of).collect())
}

/// Which database is the one of Iris, if the servers hold different ones. Those of another one
/// are left out.
///
/// # Errors
/// Returns the problem if it is not clear.
pub fn ours(
    found: &[Option<Server>],
    used: Option<&str>,
    timelines: &Timelines,
) -> Result<(String, Vec<Option<Server>>), String> {
    let mut systems: Vec<&str> = found.iter().flatten().map(|s| s.system.as_str()).collect();
    systems.sort_unstable();
    systems.dedup();
    let known = |s: &&str| {
        let known = timelines.learn(s, Known::default());
        known.is_ok_and(|k| k.timeline > 0)
    };
    let system = match (used, &systems[..]) {
        (Some(used), _) => used,
        (None, []) => return Err("no server answers".into()),
        (None, [only]) => only,
        (None, several) => match several.iter().copied().filter(known).collect::<Vec<_>>()[..] {
            [one] => one,
            _ => {
                return Err(
                    "the servers hold different databases: stop PostgreSQL on the \
                            one that is not set up as the standby yet"
                        .into(),
                )
            }
        },
    };
    let of = |s: &Option<Server>| s.clone().filter(|s| s.system == system);
    Ok((system.into(), found.iter().map(of).collect()))
}

/// The primary to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// The index of the server.
    Use(usize),
    None(String),
}

/// `found`: copies of one database; `known`: its highest timeline.
#[must_use]
pub fn choose(found: &[Option<Server>], known: i32) -> Choice {
    let mut primaries: Vec<_> = found
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((i, s.as_ref()?.timeline?)))
        .collect();
    primaries.sort_by_key(|(_, timeline)| std::cmp::Reverse(*timeline));
    match primaries[..] {
        [(_, a), (_, b), ..] if a == b => {
            Choice::None("two servers act as the primary of the same timeline".into())
        }
        [(i, timeline), ..] if timeline >= known => Choice::Use(i),
        [_, ..] => Choice::None(
            "only an outdated primary answers; the current one was promoted later".into(),
        ),
        [] if found.iter().all(Option::is_none) => Choice::None("no server answers".into()),
        [] => Choice::None("only a standby answers; `sudo iris database promote` there".into()),
    }
}

/// What the connections of the pool must belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Accepted {
    host: usize,
    system: String,
    timeline: i32,
}

#[derive(Debug)]
struct Gate {
    accepted: Mutex<(Option<Accepted>, Instant)>,
    /// Checked at each use, because one look at the servers can take longer than allowed.
    until: Mutex<Option<Instant>>,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            accepted: Mutex::new((None, Instant::now())),
            until: Mutex::new(None),
        }
    }
}

impl Gate {
    fn now(&self) -> (Option<Accepted>, Instant) {
        let gate = self.accepted.lock();
        gate.map_or_else(|e| e.into_inner().clone(), |g| g.clone())
    }

    /// Whether it changed. Then connections from before are not used again.
    fn set(&self, next: Option<Accepted>) -> bool {
        let mut gate = match self.accepted.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if gate.0 == next {
            return false;
        }
        *gate = (next, Instant::now());
        true
    }

    fn use_until(&self, end: Option<Instant>) {
        *self.until.lock().unwrap_or_else(PoisonError::into_inner) = end;
    }

    fn is_over(&self) -> bool {
        let end = *self.until.lock().unwrap_or_else(PoisonError::into_inner);
        end.is_some_and(|end| Instant::now() > end)
    }

    async fn check(&self, conn: &mut PgConnection) -> Result<(), sqlx::Error> {
        let refused = |why: &str| Err(sqlx::Error::Configuration(why.into()));
        let before = self.now();
        let Some(accepted) = before.0.as_ref().filter(|_| !self.is_over()) else {
            return refused("no database server is confirmed as the primary");
        };
        let server = ask(conn).await?;
        // A switch while the server answered: this connection may belong to the earlier one.
        if self.now() != before {
            return refused("the primary has just changed");
        }
        if server.system == accepted.system && server.timeline == Some(accepted.timeline) {
            return Ok(());
        }
        refused("this database server is not the current primary")
    }
}

/// How far the standby is behind.
#[derive(Debug, Default)]
struct Lag {
    /// The primary was here at that time.
    mark: Option<(i64, Instant)>,
    /// The standby had everything of that time.
    had_all: Option<Instant>,
}

impl Lag {
    fn update(&mut self, primary: i64, standby: i64, now: Instant) -> (i64, i64) {
        let (at, since) = *self.mark.get_or_insert((primary, now));
        if standby >= at {
            self.had_all = Some(since);
            self.mark = Some((primary, now));
        }
        let bytes = (primary - standby).max(0);
        let from = self.had_all.unwrap_or(since);
        let secs = if bytes == 0 {
            0
        } else {
            now.duration_since(from).as_secs()
        };
        (i64::try_from(secs).unwrap_or(i64::MAX), bytes)
    }
}

/// Limits of the pool.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max: u32,
    pub min: u32,
    pub lifetime: Duration,
}

type Answers = Vec<(String, Option<PeerAnswer>)>;

/// Finds the primary again and again.
pub struct Follower {
    hosts: Vec<Host>,
    timelines: Arc<Timelines>,
    peers: Option<Arc<dyn DatabasePeers>>,
    /// With the automatic switch (spec 033).
    decisions: Option<Arc<dyn DatabaseDecisions>>,
    pool: PgPool,
    gate: Arc<Gate>,
    /// Of each server.
    lag: Vec<Lag>,
    /// The database that was seen last.
    system: Option<String>,
    state: watch::Sender<DatabaseState>,
}

impl std::fmt::Debug for Follower {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hosts: Vec<_> = self.hosts.iter().map(|h| &h.address).collect();
        write!(f, "Follower({hosts:?})")
    }
}

impl Follower {
    /// `peers`: the other nodes, in a cluster.
    #[must_use]
    pub fn new(
        hosts: Vec<Host>,
        timelines: Arc<Timelines>,
        peers: Option<Arc<dyn DatabasePeers>>,
        limits: Limits,
    ) -> Self {
        let gate = Arc::new(Gate::default());
        let (at_connect, at_use) = (gate.clone(), gate.clone());
        let pool = PgPoolOptions::new()
            .max_connections(limits.max)
            .min_connections(limits.min)
            .max_lifetime(Some(limits.lifetime))
            .acquire_timeout(ACQUIRE_TIMEOUT)
            .after_connect(move |conn, _| {
                let gate = at_connect.clone();
                Box::pin(async move { gate.check(conn).await })
            })
            .before_acquire(move |_, about| {
                let (accepted, since) = at_use.now();
                let usable = accepted.is_some() && !at_use.is_over() && about.age < since.elapsed();
                Box::pin(async move { Ok(usable) })
            })
            .connect_lazy_with(hosts[0].options.clone());
        Self {
            lag: hosts.iter().map(|_| Lag::default()).collect(),
            hosts,
            timelines,
            peers,
            decisions: None,
            pool,
            gate,
            system: None,
            state: watch::Sender::new(DatabaseState::default()),
        }
    }

    /// Follows the decisions of the cluster (spec 033).
    #[must_use]
    pub fn with_decisions(mut self, decisions: Option<Arc<dyn DatabaseDecisions>>) -> Self {
        self.decisions = decisions;
        self
    }

    fn decided(&self) -> Result<Decisions, String> {
        match &self.decisions {
            Some(d) => d.now().map_err(|e| e.message),
            None => Ok(Decisions::default()),
        }
    }

    #[must_use]
    pub fn pool(&self) -> PgPool {
        self.pool.clone()
    }

    #[must_use]
    pub fn state(&self) -> watch::Receiver<DatabaseState> {
        self.state.subscribe()
    }

    /// Waits until there is a primary, then goes on in the background.
    pub async fn start(mut self) {
        let mut tries = 0;
        while let Some(problem) = self.step().await {
            if tries % LOG_WAITING_EVERY == 0 {
                tracing::warn!("waiting for the database: {problem}");
            }
            tries += 1;
            tokio::time::sleep(EVERY).await;
        }
        tokio::spawn(async move {
            let mut before = None;
            loop {
                tokio::time::sleep(EVERY).await;
                let problem = self.step().await;
                if problem != before {
                    match &problem {
                        Some(problem) => tracing::error!("database: {problem}"),
                        None => tracing::info!("database: the primary answers again"),
                    }
                    before = problem;
                }
            }
        });
    }

    /// One look at the servers. Gives why none is used.
    pub async fn step(&mut self) -> Option<String> {
        let probes = self.hosts.iter().map(|h| probe(&h.options));
        let found = futures::future::join_all(probes).await;
        let problem = self.decide(&found).await.err();
        let state = DatabaseState {
            servers: self.describe(&found),
            problem: problem.clone(),
            auto: self.auto(),
        };
        self.state.send_replace(state);
        problem
    }

    fn auto(&self) -> Option<AutoSwitch> {
        if self.hosts.len() < 3 {
            return None;
        }
        let now = self.decided().ok()?;
        Some(AutoSwitch {
            on: now.auto,
            switches: now.number,
            pending: now.pending().map(Into::into),
        })
    }

    /// The rules of the automatic switch for a primary that this node would use.
    async fn may_use(&mut self, next: &Accepted, sure: bool, asked: Instant) -> Result<(), String> {
        let now = self.decided()?;
        if !now.auto {
            self.gate.use_until(None);
            return Ok(());
        }
        if sure {
            self.gate.use_until(Some(asked + USES_FOR));
        } else if self.gate.is_over() {
            self.gate.set(None);
            return Err("fewer than half of the Iris nodes answer".into());
        }
        if self.gate.now().0.as_ref() == Some(next) {
            return Ok(());
        }
        let host = &self.hosts[next.host];
        if marked(&host.options).await == Some(next.timeline) {
            return Ok(());
        }
        self.gate.set(None);
        Err(format!(
            "no standby has confirmed yet that {} is the primary",
            host.address
        ))
    }

    fn known(&self, system: &str, seen: i32) -> Result<Known, String> {
        let seen = Known {
            timeline: seen,
            decided: false,
        };
        self.timelines.learn(system, seen).map_err(|e| e.message)
    }

    async fn decide(&mut self, found: &[Option<Server>]) -> Result<(), String> {
        let current = self.gate.now().0;
        let used = current.as_ref().map(|c| c.system.as_str());
        let used = used.or(self.system.as_deref());
        let (system, found) =
            ours(found, used, &self.timelines).inspect_err(|_| self.timelines.set_seen(None))?;
        self.system = Some(system.clone());
        let highest = found.iter().flatten().filter_map(|s| s.timeline).max();
        let asked = Instant::now();
        let (known, answers) = match self.agree(&system, highest.unwrap_or(0)).await {
            Ok(agreed) => agreed,
            Err(problem) => {
                // It cannot be stored, but the server that is used is outdated all the same.
                if current.is_some_and(|c| highest > Some(c.timeline)) {
                    self.gate.set(None);
                }
                return Err(problem);
            }
        };
        // The server from before may have changes that the new one lacks.
        let pending = self.decided()?.pending().map(ToString::to_string);
        let pending = pending.filter(|_| !known.decided);
        if pending.is_some() {
            self.gate.set(None);
        }
        let i = match choose(&found, known.timeline) {
            Choice::Use(i) => i,
            Choice::None(problem) => {
                self.timelines.set_seen(None);
                // Otherwise it may only be away for a moment, and its connections stay good.
                if current.is_some_and(|c| c.timeline < known.timeline) {
                    self.gate.set(None);
                }
                return Err(problem);
            }
        };
        self.timelines.set_seen(Some(known.timeline));
        if let Some(server) = pending {
            return Err(format!("the database moves to {server}"));
        }
        let sure = confirmed(known.timeline, &answers);
        if sure && known.decided {
            let settled = self.timelines.settle(&system, known.timeline);
            settled.map_err(|e| e.message)?;
        }
        let next = Accepted {
            host: i,
            system,
            timeline: known.timeline,
        };
        if !known.decided {
            self.may_use(&next, sure, asked).await?;
        } else {
            self.gate.use_until(None);
        }
        if current.as_ref() == Some(&next) {
            return Ok(());
        }
        if !known.decided && !sure {
            self.gate.set(None);
            return Err(format!(
                "{} acts as the primary, but fewer than half of the Iris nodes confirm it",
                self.hosts[i].address
            ));
        }
        self.pool.set_connect_options(self.hosts[i].options.clone());
        self.gate.set(Some(next));
        self.lag = self.hosts.iter().map(|_| Lag::default()).collect();
        tracing::info!(
            "database: using {}, timeline {}",
            self.hosts[i].address,
            known.timeline
        );
        Ok(())
    }

    /// Stores what was seen, tells the other nodes, and stores what they know.
    async fn agree(&self, system: &str, seen: i32) -> Result<(Known, Answers), String> {
        let known = self.known(system, seen)?;
        let Some(peers) = &self.peers else {
            return Ok((known, vec![]));
        };
        let answers = peers.tell(system, known.timeline).await;
        let told = answers.iter().flat_map(|(_, a)| a).map(|a| a.timeline);
        let known = self.known(system, told.max().unwrap_or(0))?;
        Ok((known, answers))
    }

    fn describe(&mut self, found: &[Option<Server>]) -> Vec<DatabaseServer> {
        let used = self.gate.now().0;
        let primary = used
            .as_ref()
            .and_then(|a| found[a.host].as_ref())
            .map(|s| s.position);
        let system = self.system.clone();
        let foreign = |s: &Server| system.as_ref().is_some_and(|ours| *ours != s.system);
        let same = found.iter().flatten().filter(|s| !foreign(s));
        let highest = same.filter_map(|s| s.timeline).max();
        let lag = &mut self.lag;
        let of = |(i, host): (usize, &Host)| {
            let mut behind = None;
            let role = match &found[i] {
                None => ServerRole::Unreachable,
                Some(s) if foreign(s) => ServerRole::Foreign,
                Some(s) => match (s.timeline, &used) {
                    (Some(t), Some(a)) if a.host == i && a.timeline == t => ServerRole::Primary,
                    (Some(_), Some(_)) => ServerRole::Outdated,
                    (Some(t), None) if Some(t) != highest => ServerRole::Outdated,
                    (Some(_), None) => ServerRole::Unconfirmed,
                    (None, _) => {
                        behind = primary.map(|p| lag[i].update(p, s.position, Instant::now()));
                        ServerRole::Standby
                    }
                },
            };
            DatabaseServer {
                address: host.address.clone(),
                role,
                behind_secs: behind.map(|b| b.0),
                behind_bytes: behind.map(|b| b.1),
            }
        };
        self.hosts.iter().enumerate().map(of).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(system: &str, timeline: Option<i32>) -> Option<Server> {
        Some(Server {
            system: system.into(),
            timeline,
            position: 0,
        })
    }

    #[test]
    fn only_the_newest_primary_is_used() {
        let used = |found: &[Option<Server>], known: i32| match choose(found, known) {
            Choice::Use(i) => Ok(i),
            Choice::None(problem) => Err(problem),
        };
        let (one, two) = (server("7", Some(1)), server("7", Some(2)));
        let standby = server("7", None);
        assert_eq!(used(&[one.clone(), standby.clone()], 1), Ok(0));
        assert_eq!(used(&[one.clone(), two.clone()], 1), Ok(1), "both at once");
        assert_eq!(used(&[None, two.clone()], 0), Ok(1));
        for (found, known, why) in [
            (vec![one.clone(), None], 2, "outdated"),
            (vec![one.clone(), standby.clone()], 2, "outdated"),
            (vec![None, standby], 1, "promote"),
            (vec![None, None], 1, "no server"),
            (vec![one.clone(), one], 1, "same timeline"),
        ] {
            let problem = used(&found, known).unwrap_err();
            assert!(problem.contains(why), "{problem}");
        }
    }

    #[test]
    fn a_foreign_database_changes_nothing() {
        let dir = std::env::temp_dir().join(format!("iris-ours-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let timelines = Timelines::open(&dir).unwrap();
        let both = [server("8", Some(5)), server("7", Some(1))];
        assert!(ours(&both, None, &timelines).is_err(), "not clear yet");
        let seen = Known {
            timeline: 1,
            decided: false,
        };
        timelines.learn("7", seen).unwrap();
        for used in [None, Some("7")] {
            let (system, found) = ours(&both, used, &timelines).unwrap();
            assert_eq!(system, "7");
            assert_eq!(found, [None, server("7", Some(1))]);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_change_during_the_check_refuses_the_connection() {
        let Ok(dsn) = std::env::var("IRIS_TEST_DATABASE_URL") else {
            eprintln!("skipped: IRIS_TEST_DATABASE_URL is not set");
            return;
        };
        let options = servers(&dsn, &[]).unwrap().remove(0).options;
        let mut conn = options.connect().await.unwrap();
        let server = ask(&mut conn).await.unwrap();
        let accepted = |host| Accepted {
            host,
            system: server.system.clone(),
            timeline: server.timeline.unwrap(),
        };
        let gate = Gate::default();
        gate.set(Some(accepted(0)));
        gate.check(&mut conn).await.unwrap();
        // The check has started and waits for the server; then the primary changes.
        let mut check = Box::pin(gate.check(&mut conn));
        assert!(futures::poll!(check.as_mut()).is_pending());
        gate.set(Some(accepted(1)));
        assert!(check.await.is_err());
    }

    #[test]
    fn addresses() {
        let dsn = "postgres://iris:pw@old/iris";
        let of = |hosts: &[(String, u16)]| -> Vec<String> {
            let all = servers(dsn, hosts).unwrap();
            all.into_iter().map(|h| h.address).collect()
        };
        assert_eq!(of(&[]), ["old:5432"]);
        assert_eq!(
            of(&[("a".into(), 1), ("::1".into(), 2)]),
            ["a:1", "[::1]:2"]
        );
    }

    #[test]
    fn how_long_the_standby_is_behind() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut lag = Lag::default();
        assert_eq!(lag.update(100, 100, at(0)), (0, 0));
        assert_eq!(lag.update(200, 150, at(3)), (3, 50));
        assert_eq!(lag.update(300, 210, at(6)), (3, 90), "it keeps up");
        assert_eq!(lag.update(400, 210, at(9)), (6, 190));
        assert_eq!(lag.update(500, 210, at(66)), (63, 290), "it stands still");
        assert_eq!(lag.update(500, 500, at(69)), (0, 0));
    }

    #[test]
    fn a_node_alone_stops_in_time() {
        let gate = Gate::default();
        assert!(!gate.is_over(), "without the automatic switch");
        gate.use_until(Some(Instant::now() + USES_FOR));
        assert!(!gate.is_over());
        gate.use_until(Instant::now().checked_sub(Duration::from_millis(1)));
        assert!(gate.is_over());
        gate.use_until(None);
        assert!(!gate.is_over());
        assert!(USES_FOR < iris_cluster::switch::LOST_FOR);
    }

    #[test]
    fn a_standby_that_stands_still_does_not_hide_behind_the_other() {
        let start = Instant::now();
        let mut lags = [Lag::default(), Lag::default()];
        let mut last = [(0, 0); 2];
        for i in 0..100_i64 {
            let now = start + Duration::from_secs(i.unsigned_abs());
            last = [
                lags[0].update(i * 10, i * 10, now),
                lags[1].update(i * 10, 5, now),
            ];
        }
        assert_eq!(last[0], (0, 0));
        assert!(last[1].0 > 60, "{last:?}");
    }
}
