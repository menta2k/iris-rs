//! Starts the repair of the database server on this node (spec 033 US2). The repair itself runs
//! as root, and checks again whether it is needed and safe: see `iris database repair`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use iris_cluster::switch::{DatabaseDecisions, REPAIR_SOCKET};
use iris_core::database_state::{DatabaseState, ServerRole};
use sqlx::PgPool;
use tokio::io::AsyncReadExt;
use tokio::sync::watch;

use super::{note, Servers};

const EVERY: Duration = Duration::from_secs(5);
/// A standby may be away for some time, and comes back without help.
const AWAY_FOR: Duration = Duration::from_secs(60);
/// A full copy of a large database takes long.
const REPAIRED_WITHIN: Duration = Duration::from_secs(24 * 3600);
/// The pause after each failure.
const PAUSES: [Duration; 4] = [
    Duration::from_secs(60),
    Duration::from_secs(300),
    Duration::from_secs(900),
    Duration::from_secs(3600),
];

pub struct Repairer {
    pub servers: Servers,
    /// The server on this node.
    pub here: usize,
    pub node_id: String,
    pub decisions: Arc<dyn DatabaseDecisions>,
    pub state: watch::Receiver<DatabaseState>,
    pub pool: PgPool,
}

impl std::fmt::Debug for Repairer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Repairer({})", self.here)
    }
}

/// How long a state must last before the repair. `None`: nothing is wrong.
fn patience(role: ServerRole, receives: bool) -> Option<Duration> {
    match role {
        ServerRole::Outdated => Some(EVERY),
        ServerRole::Standby if !receives => Some(AWAY_FOR),
        ServerRole::Unreachable => Some(AWAY_FOR),
        // Another database is a matter for a person.
        _ => None,
    }
}

async fn ask_root() -> Result<(), String> {
    let ask = async {
        let mut answer = String::new();
        let mut stream = tokio::net::UnixStream::connect(REPAIR_SOCKET).await?;
        stream.read_to_string(&mut answer).await?;
        Ok::<_, std::io::Error>(answer)
    };
    let answer = tokio::time::timeout(REPAIRED_WITHIN, ask)
        .await
        .map_err(|_| "it takes longer than a day".to_string())?
        .map_err(|e| format!("{REPAIR_SOCKET}: {e}"))?;
    match answer.trim() {
        "ok" => Ok(()),
        "" => Err("another repair runs, or it ended without a word: see `journalctl`".into()),
        problem => Err(problem.into()),
    }
}

enum Seen {
    Unknown,
    Well,
    /// For how long it may stay so.
    Wrong(Duration),
}

impl Repairer {
    async fn see(&self) -> Seen {
        self.look().await.unwrap_or(Seen::Unknown)
    }

    async fn look(&self) -> Option<Seen> {
        let now = self.decisions.now().ok()?;
        if !now.auto {
            return Some(Seen::Well);
        }
        let address = &self.servers.0[self.here].address;
        let role = {
            let state = self.state.borrow();
            state.servers.iter().find(|s| s.address == *address)?.role
        };
        if matches!(role, ServerRole::Unconfirmed | ServerRole::Foreign) {
            return None;
        }
        let receives = if role == ServerRole::Standby {
            // One that does not say it is not wrong: it may have just started.
            self.servers.look(self.here).await.ok()?.receives
        } else {
            false
        };
        Some(patience(role, receives).map_or(Seen::Well, Seen::Wrong))
    }

    /// A problem that is over, also one of before a restart of Iris.
    async fn clear(&self) -> bool {
        let sql = "UPDATE database_repairs SET problem = '', tried_at = now() \
                   WHERE server = $1 AND problem <> ''";
        let done = sqlx::query(sql).bind(&self.servers.0[self.here].address);
        note(&self.pool, done).await.is_ok()
    }

    async fn record(&self, problem: &str) {
        let sql = "INSERT INTO database_repairs (server, node_id, problem) VALUES ($1, $2, $3) \
                   ON CONFLICT (server) DO UPDATE SET node_id = EXCLUDED.node_id, \
                   problem = EXCLUDED.problem, tried_at = now()";
        let done = sqlx::query(sql)
            .bind(&self.servers.0[self.here].address)
            .bind(&self.node_id)
            .bind(problem);
        if let Err(e) = note(&self.pool, done).await {
            tracing::warn!("the repair of the database server is not recorded: {e}");
        }
    }

    /// Never ends.
    pub async fn run(self) {
        let mut since: Option<Instant> = None;
        let mut failures = 0;
        let mut cleared = false;
        loop {
            tokio::time::sleep(EVERY).await;
            let patience = match self.see().await {
                Seen::Unknown => continue,
                Seen::Well => {
                    if !cleared {
                        cleared = self.clear().await;
                    }
                    (since, failures) = (None, 0);
                    continue;
                }
                Seen::Wrong(patience) => patience,
            };
            if since.get_or_insert_with(Instant::now).elapsed() < patience {
                continue;
            }
            tracing::warn!("the database server of this node does not follow: repairing it");
            let done = ask_root().await;
            since = None;
            match done {
                Ok(()) => {
                    tracing::info!("the database server of this node follows the primary again");
                    failures = 0;
                    self.record("").await;
                }
                Err(problem) => {
                    tracing::error!("the repair of the database server failed: {problem}");
                    cleared = false;
                    self.record(&problem).await;
                    tokio::time::sleep(PAUSES[failures.min(PAUSES.len() - 1)]).await;
                    failures += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_server_that_does_not_follow_is_repaired() {
        assert_eq!(patience(ServerRole::Outdated, false), Some(EVERY));
        assert_eq!(patience(ServerRole::Standby, false), Some(AWAY_FOR));
        assert_eq!(patience(ServerRole::Unreachable, false), Some(AWAY_FOR));
        for (role, receives) in [
            (ServerRole::Standby, true),
            (ServerRole::Primary, false),
            (ServerRole::Unconfirmed, false),
            (ServerRole::Foreign, false),
        ] {
            assert_eq!(patience(role, receives), None, "{role:?}");
        }
    }
}
