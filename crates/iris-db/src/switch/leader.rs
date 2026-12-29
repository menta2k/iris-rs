//! What the leader of the cluster does for the database: it moves it when the primary is lost,
//! finishes what an earlier leader began, and keeps the standbys connected (spec 033).

use std::sync::Arc;
use std::time::{Duration, Instant};

use iris_cluster::database::{DatabasePeers, Known, Timelines};
use iris_cluster::state::Leadership;
use iris_cluster::switch::{choose, lost, Change, DatabaseDecisions, Decisions, Watch};
use sqlx::PgPool;

use super::{note, Look, Servers};
use crate::follow::{self, ours, Choice, Server};

const EVERY: Duration = Duration::from_secs(1);
/// So that the leader role does not move while the servers still change.
const STABLE_FOR: Duration = Duration::from_secs(60);
const HAND_OVER_EVERY: Duration = Duration::from_secs(600);

type Looks = [Result<Look, String>];

pub struct Parts {
    pub servers: Servers,
    /// The node of Iris on each server, if there is one.
    pub nodes: Vec<Option<String>>,
    pub decisions: Arc<dyn DatabaseDecisions>,
    pub leadership: Arc<dyn Leadership>,
    pub peers: Arc<dyn DatabasePeers>,
    pub timelines: Arc<Timelines>,
    pub pool: PgPool,
}

impl std::fmt::Debug for Parts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Parts({:?})", self.servers)
    }
}

pub struct Leader {
    parts: Parts,
    watch: Watch,
    /// The primary, and since when all is well with it.
    stable: Option<(usize, Instant)>,
    handed_over: Option<Instant>,
    recorded: u64,
}

impl std::fmt::Debug for Leader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Leader({:?})", self.parts.servers)
    }
}

/// This node was the only leader at one moment in this term.
struct Sure {
    term: u64,
}

impl Leader {
    #[must_use]
    pub fn new(parts: Parts) -> Self {
        Self {
            parts,
            watch: Watch::default(),
            stable: None,
            handed_over: None,
            recorded: 0,
        }
    }

    /// Never ends.
    pub async fn run(mut self) {
        let mut before = None;
        loop {
            tokio::time::sleep(EVERY).await;
            if !self.parts.leadership.is_leader() {
                (self.watch, self.stable, before) = (Watch::default(), None, None);
                continue;
            }
            let problem = self.step().await.err();
            if problem != before {
                if let Some(problem) = &problem {
                    tracing::warn!("switch of the database: {problem}");
                }
                before = problem;
            }
        }
    }

    async fn step(&mut self) -> Result<(), String> {
        let now = self.parts.decisions.now().map_err(|e| e.message)?;
        if !now.auto {
            self.parts.decisions.asked();
            self.watch = Watch::default();
            return Ok(());
        }
        if now.pending().is_some() {
            return self.finish().await;
        }
        let looks = self.parts.servers.look_at_all().await;
        let found: Vec<Option<Server>> = looks
            .iter()
            .map(|l| l.as_ref().ok().map(|l| l.server.clone()))
            .collect();
        let (system, found) = ours(&found, None, &self.parts.timelines)
            .inspect_err(|_| self.watch = Watch::default())?;
        let highest = found.iter().flatten().filter_map(|s| s.timeline).max();
        let mut known = self.learn(&system, highest.unwrap_or(0))?;
        let answers = self.parts.peers.tell(&system, known).await;
        let told = answers.iter().flat_map(|(_, a)| a).map(|a| a.timeline);
        known = self.learn(&system, told.max().unwrap_or(0))?;
        let primary = follow::choose(&found, known);
        let here = match &primary {
            Choice::Use(i) => found[*i].as_ref().and_then(|s| s.timeline),
            Choice::None(_) => None,
        };
        let gone = lost(known, here, &answers);
        let asked = self.parts.decisions.asked();
        if self.watch.look(gone, Instant::now()) || asked {
            self.stable = None;
            return self.switch(&system, known, &found).await;
        }
        match primary {
            Choice::Use(i) if !gone => {
                let node = self.parts.nodes[i].clone();
                let answers = |n: &String| answers.iter().any(|(a, told)| a == n && told.is_some());
                self.care(i, &looks).await?;
                self.record(&now).await;
                self.lead_from(i, node.filter(answers), &looks).await;
                Ok(())
            }
            Choice::Use(_) => Err("most nodes do not reach the primary".into()),
            Choice::None(problem) => Err(problem),
        }
    }

    fn learn(&self, system: &str, timeline: i32) -> Result<i32, String> {
        let seen = Known {
            timeline,
            decided: false,
        };
        let known = self.parts.timelines.learn(system, seen);
        known.map(|k| k.timeline).map_err(|e| e.message)
    }

    /// Makes certain that this node leads, and that no earlier decision can still turn up.
    async fn sure(&self) -> Result<(Decisions, Sure), String> {
        let term = self.parts.leadership.state().term.get();
        let now = self.parts.decisions.sure().await.map_err(|e| e.message)?;
        Ok((now, Sure { term }))
    }

    fn still(&self, sure: &Sure) -> Result<(), String> {
        let state = self.parts.leadership.state();
        if state.term.get() == sure.term && self.parts.leadership.is_leader() {
            return Ok(());
        }
        Err("another node leads now".into())
    }

    /// For `Servers::follow` and `promote`. `number`: of the switch that is to be finished;
    /// `None`: only if there is none.
    async fn allowed(&self, number: Option<u64>) -> Result<(), String> {
        let (now, sure) = self.sure().await?;
        let same = match number {
            Some(number) => now.pending().is_some() && now.number == number,
            None => now.auto && now.pending().is_none(),
        };
        if same {
            return self.still(&sure);
        }
        Err("another decision came first".into())
    }

    /// The highest timeline that any server or node knows.
    async fn highest(&self, system: &str) -> Result<i32, String> {
        let looks = self.parts.servers.look_at_all().await;
        let ours = looks.iter().flatten().filter(|l| l.server.system == system);
        let seen = ours.filter_map(|l| l.server.timeline).max();
        let known = self.learn(system, seen.unwrap_or(0))?;
        let answers = self.parts.peers.tell(system, known).await;
        let told = answers.iter().flat_map(|(_, a)| a).map(|a| a.timeline);
        self.learn(system, told.max().unwrap_or(0))
    }

    async fn add(&self, change: Change) -> Result<(), String> {
        match self.parts.decisions.add(change).await {
            Ok(true) => Ok(()),
            Ok(false) => Err("another decision came first".into()),
            Err(e) => Err(e.message),
        }
    }

    /// FR-004. After a failure the standbys stay detached until [`Self::care`] finds a primary.
    async fn switch(
        &mut self,
        system: &str,
        known: i32,
        found: &[Option<Server>],
    ) -> Result<(), String> {
        let servers = &self.parts.servers;
        let is_standby = |s: &Option<Server>| {
            s.as_ref()
                .is_some_and(|s| s.timeline.is_none() && s.system == system)
        };
        let standbys: Vec<usize> = (0..found.len())
            .filter(|i| is_standby(&found[*i]))
            .collect();
        let [a, b] = standbys[..] else {
            return Err("it needs two standbys that answer".into());
        };
        let (now, sure) = self.sure().await?;
        if !now.auto || now.pending().is_some() {
            return Err("another decision came first".into());
        }
        tracing::warn!("the database moves: detaching both standbys from the primary");
        let (one, two) = futures::join!(servers.detach(a), servers.detach(b));
        one.and(two)?;
        let (one, two) = futures::join!(servers.has(a), servers.has(b));
        let has = [(a, Some(one?)), (b, Some(two?))];
        let best = choose(&has)?;
        // Both are cut off and stay so; otherwise one could have got more meanwhile.
        for (i, before) in has {
            let after = servers.has(i).await?;
            if Some(after) != before {
                return Err("a standby still changes".into());
            }
            if i == best && after.timeline != known {
                return Err("no standby has the data of the last primary".into());
            }
        }
        self.still(&sure)?;
        let promote = Change::Promote {
            number: now.number + 1,
            server: servers.0[best].address.clone(),
            base: known,
        };
        self.add(promote).await?;
        self.watch = Watch::default();
        self.finish().await
    }

    /// Brings the decided switch to its end. Each step may already be done.
    async fn finish(&mut self) -> Result<(), String> {
        let servers = &self.parts.servers;
        let (now, _) = self.sure().await?;
        let Some(address) = now.pending() else {
            return Ok(());
        };
        let new = servers
            .position(address)
            .ok_or_else(|| format!("{address} is not in data.database.hosts of this node"))?;
        let look = servers.look(new).await?;
        if look.synchronous != servers.synchronous() {
            servers.set_synchronous(new, true).await?;
        }
        if look.server.timeline.is_none() {
            if self.highest(&look.server.system).await? > now.base {
                self.add(Change::Off).await?;
                tracing::error!(
                    "the automatic switch is off: somebody has made another server the primary \
                     while the database moved to {address}"
                );
                return Ok(());
            }
            servers.detach(new).await?;
            tracing::warn!("the database moves: {address} becomes the primary");
            let allowed = self.allowed(Some(now.number));
            servers.promote(new, now.base, allowed).await?;
        }
        let server = servers.look(new).await?.server;
        let timeline = server.timeline;
        let timeline = timeline.ok_or_else(|| format!("{address} is not the primary yet"))?;
        self.learn(&server.system, timeline)?;
        for i in (0..servers.0.len()).filter(|i| *i != new) {
            // One that does not answer, or the old primary, comes back later.
            if let Ok(look) = servers.look(i).await {
                self.connect(i, &look, new, Some(now.number)).await?;
            }
        }
        servers.mark(new, false).await?;
        self.add(Change::Done(now.number)).await?;
        tracing::warn!("the database has moved: {address} is the primary, timeline {timeline}");
        Ok(())
    }

    /// Makes a standby follow `primary`, if it does not.
    async fn connect(
        &self,
        i: usize,
        look: &Look,
        primary: usize,
        number: Option<u64>,
    ) -> Result<(), String> {
        let servers = &self.parts.servers;
        if look.server.timeline.is_some() || look.conninfo == servers.conninfo(i, look, primary) {
            return Ok(());
        }
        let allowed = self.allowed(number);
        servers.follow(i, look, primary, allowed).await?;
        let (standby, to) = (&servers.0[i].address, &servers.0[primary].address);
        tracing::info!("database: {standby} was told to follow {to}");
        Ok(())
    }

    /// Repairs small things. Asks the cluster first, because an earlier leader may have begun a
    /// switch.
    async fn care(&self, primary: usize, looks: &Looks) -> Result<(), String> {
        let servers = &self.parts.servers;
        let Ok(at) = &looks[primary] else {
            return Err("the primary does not say everything to the role for a switch".into());
        };
        let system = &at.server.system;
        let standbys: Vec<(usize, &Look)> = looks
            .iter()
            .enumerate()
            .filter_map(|(i, l)| Some((i, l.as_ref().ok()?)))
            .filter(|(_, l)| l.server.timeline.is_none() && l.server.system == *system)
            .collect();
        let follows = |(i, l): &(usize, &Look)| {
            l.conninfo == servers.conninfo(*i, l, primary)
                && at.slots.contains(&servers.0[*i].name)
                && l.slots.is_empty()
        };
        let fine = standbys.iter().all(follows)
            && at.synchronous == servers.synchronous()
            && Some(at.marked) == at.server.timeline;
        if fine {
            return Ok(());
        }
        self.allowed(None).await?;
        if at.synchronous != servers.synchronous() {
            servers.set_synchronous(primary, true).await?;
        }
        for (i, look) in standbys {
            if !look.slots.is_empty() {
                servers.drop_slots(i).await?;
            }
            servers.keep_for(i, primary).await?;
            self.connect(i, look, primary, None).await?;
        }
        if Some(at.marked) != at.server.timeline {
            servers.mark(primary, false).await?;
        }
        Ok(())
    }

    /// FR-007. `node`: the one on the primary, if it answers.
    async fn lead_from(&mut self, primary: usize, node: Option<String>, looks: &Looks) {
        if looks.iter().any(Result::is_err) {
            self.stable = None;
            return;
        }
        let now = Instant::now();
        let since = match self.stable {
            Some((i, since)) if i == primary => since,
            _ => now,
        };
        self.stable = Some((primary, since));
        let recently = |at: Instant| now.duration_since(at) < HAND_OVER_EVERY;
        let Some(node) = node else { return };
        if now.duration_since(since) < STABLE_FOR || self.handed_over.is_some_and(recently) {
            return;
        }
        self.handed_over = Some(now);
        match self.parts.decisions.hand_over(&node).await {
            Ok(()) => tracing::info!("{node} has the primary database, so it becomes the leader"),
            Err(e) => tracing::info!("{node} could not become the leader: {}", e.message),
        }
    }

    /// For the alert and the dashboard.
    async fn record(&mut self, now: &Decisions) {
        if now.number == 0 || self.recorded == now.number {
            return;
        }
        let sql = "INSERT INTO database_switches (number, server) VALUES ($1, $2) \
                   ON CONFLICT (number) DO NOTHING";
        let number = i64::try_from(now.number).unwrap_or(i64::MAX);
        let done = sqlx::query(sql).bind(number).bind(&now.server);
        match note(&self.parts.pool, done).await {
            Ok(()) => self.recorded = now.number,
            // Iris follows the switch some seconds later.
            Err(e) => tracing::debug!("the switch is not recorded yet: {e}"),
        }
    }
}
