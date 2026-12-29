//! The steps of a switch on three database servers (spec 033), as the role for the replication.
//! When and to which server is decided in `iris_cluster::switch`.

mod leader;
mod repair;

use std::future::Future;
use std::net::IpAddr;
use std::time::Duration;

use iris_cluster::switch::Has;
use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{ConnectOptions, Connection, PgPool};

use crate::follow::{Host, Server, PROBE};

pub use leader::{Leader, Parts};
pub use repair::Repairer;

/// The login of the standbys, and of Iris for a switch.
pub const ROLE: &str = "iris_replication";
/// With the password of that role, beside `pg_hba.conf` on each server.
pub const PASSFILE: &str = "iris.pgpass";
/// Keeps the WAL for the standby, if there is only one.
pub const ONLY_SLOT: &str = "iris_standby";
const PREFIX: &str = "iris_";
const SESSION: &str = "iris-switch";

const CONNECTS_WITHIN: Duration = Duration::from_secs(2);
const STEP_WITHIN: Duration = Duration::from_secs(4);
const LETS_GO_WITHIN: Duration = Duration::from_secs(10);
const PROMOTES_WITHIN: Duration = Duration::from_secs(40);
/// PostgreSQL may try once more with the old address before it has read the new settings.
const QUIET_LOOKS: u32 = 10;
const LOOKS_EVERY: Duration = Duration::from_millis(100);
/// libpq can insist on SCRAM from this version on.
const KNOWS_REQUIRE_AUTH: i32 = 160_000;

/// The name of a server as a standby, and of its slot. Not from its position in the
/// configuration, which may differ between nodes.
#[must_use]
pub fn name_of(ip: &IpAddr) -> String {
    let part = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    let ip: String = ip.to_string().chars().map(part).collect();
    format!("{PREFIX}{ip}")
}

/// `primary_conninfo` of the standby `name` that follows the server at `ip` and `port`.
/// Without the password: PostgreSQL logs changed settings.
#[must_use]
pub fn conninfo(at: (&IpAddr, u16), passfile: &str, name: &str, version: i32) -> String {
    let scram = if version >= KNOWS_REQUIRE_AUTH {
        " require_auth=scram-sha-256"
    } else {
        ""
    };
    format!(
        "host={} port={} user={ROLE} passfile={passfile} application_name={name} \
         connect_timeout=5 keepalives_idle=10 keepalives_interval=5 keepalives_count=3{scram}",
        at.0, at.1
    )
}

/// `synchronous_standby_names`: one of the others has each confirmed write. With their names,
/// so that a copy that is being made does not count.
#[must_use]
pub fn synchronous(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    format!("ANY 1 ({})", names.join(", "))
}

/// A database server of Iris.
#[derive(Debug, Clone)]
pub struct One {
    /// As it was configured.
    pub address: String,
    pub ip: IpAddr,
    pub port: u16,
    pub name: String,
    /// The database of Iris, as [`ROLE`].
    options: PgConnectOptions,
}

impl One {
    #[must_use]
    pub fn new(host: &Host, ip: IpAddr, password: &str) -> Self {
        let options = host.options.clone();
        let database = options.get_database();
        let database = database
            .unwrap_or_else(|| options.get_username())
            .to_string();
        Self {
            address: host.address.clone(),
            port: options.get_port(),
            name: name_of(&ip),
            options: options
                .username(ROLE)
                .password(password)
                .database(&database)
                .application_name(SESSION)
                // Nothing that somebody else made in this database is called.
                .options([("search_path", "pg_catalog")]),
            ip,
        }
    }
}

/// What a server says to [`ROLE`].
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Look {
    #[sqlx(flatten)]
    pub server: Server,
    /// Whether a standby gets the changes of a primary now.
    pub receives: bool,
    /// Whether a standby has applied everything that it has stored. What it has stored may be
    /// confirmed, also if a query or a pause keeps it from being applied.
    pub applied: bool,
    pub conninfo: String,
    pub synchronous: String,
    /// Which of the others get the changes of this one now.
    pub sends_to: Vec<String>,
    /// Slots of ours. A standby must have none, because they would keep its WAL.
    pub slots: Vec<String>,
    /// The timeline in the data, see [`Has`].
    pub marked: i32,
    pub version: i32,
    /// Whether `pg_rewind` can repair it.
    pub rewinds: bool,
    pub passfile: String,
}

fn look_sql() -> String {
    format!(
        "SELECT p.*, \
         EXISTS (SELECT FROM pg_catalog.pg_stat_wal_receiver WHERE status = 'streaming') AS receives, \
         (pg_last_wal_replay_lsn() >= coalesce(pg_last_wal_receive_lsn(), '0/0') AND \
             EXISTS (SELECT FROM pg_catalog.pg_stat_activity WHERE backend_type = 'startup' AND \
             wait_event IN ('RecoveryRetrieveRetryInterval', 'RecoveryWalStream'))) IS TRUE \
             AS applied, \
         current_setting('primary_conninfo') AS conninfo, \
         current_setting('synchronous_standby_names') AS synchronous, \
         ARRAY(SELECT application_name FROM pg_catalog.pg_stat_replication \
             WHERE state = 'streaming') AS sends_to, \
         ARRAY(SELECT slot_name::text FROM pg_catalog.pg_replication_slots \
             WHERE starts_with(slot_name, '{PREFIX}')) AS slots, \
         coalesce((SELECT timeline FROM iris_switch.primary_server), 0) AS marked, \
         current_setting('server_version_num')::int AS version, \
         (current_setting('wal_log_hints')::bool OR current_setting('data_checksums')::bool) AS rewinds, \
         regexp_replace(current_setting('hba_file'), '[^/]*$', '{PASSFILE}') AS passfile \
         FROM ({PROBE}) p"
    )
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Not longer than `within`. The server may do it all the same.
async fn soon<T>(
    within: Duration,
    what: &str,
    step: impl std::future::Future<Output = Result<T, sqlx::Error>>,
) -> Result<T, String> {
    match tokio::time::timeout(within, step).await {
        Ok(done) => done.map_err(|e| format!("{what}: {e}")),
        Err(_) => Err(format!("{what}: no answer")),
    }
}

/// A note for the dashboard and the alerts. It does not wait for a standby: the one who writes it
/// may be the one who has to bring the standby back.
async fn note(
    pool: &PgPool,
    query: sqlx::query::Query<'_, sqlx::Postgres, sqlx::postgres::PgArguments>,
) -> Result<(), String> {
    let write = async {
        let mut tx = pool.begin().await?;
        sqlx::query("SET LOCAL synchronous_commit = local")
            .execute(&mut *tx)
            .await?;
        query.execute(&mut *tx).await?;
        tx.commit().await
    };
    soon(STEP_WITHIN * 2, "the database", write).await
}

/// All servers, in the order of the configuration.
#[derive(Debug, Clone)]
pub struct Servers(pub Vec<One>);

impl Servers {
    fn names(&self) -> Vec<String> {
        self.0.iter().map(|s| s.name.clone()).collect()
    }

    #[must_use]
    pub fn synchronous(&self) -> String {
        synchronous(&self.names())
    }

    #[must_use]
    pub fn position(&self, address: &str) -> Option<usize> {
        self.0.iter().position(|s| s.address == address)
    }

    async fn connect(&self, i: usize) -> Result<PgConnection, String> {
        let one = &self.0[i];
        soon(CONNECTS_WITHIN, &one.address, one.options.connect()).await
    }

    /// # Errors
    /// Returns why the server cannot be asked.
    pub async fn look(&self, i: usize) -> Result<Look, String> {
        let mut conn = self.connect(i).await?;
        let sql = look_sql();
        let asked = sqlx::query_as(&sql).fetch_one(&mut conn);
        let look = soon(STEP_WITHIN, &self.0[i].address, asked).await?;
        let _ = tokio::time::timeout(CONNECTS_WITHIN, conn.close()).await;
        Ok(look)
    }

    pub async fn look_at_all(&self) -> Vec<Result<Look, String>> {
        futures::future::join_all((0..self.0.len()).map(|i| self.look(i))).await
    }

    async fn run(&self, i: usize, statements: &[String]) -> Result<(), String> {
        let mut conn = self.connect(i).await?;
        for sql in statements {
            // `ALTER SYSTEM` must be a statement of its own.
            let step = sqlx::query(sql).execute(&mut conn);
            soon(STEP_WITHIN, &self.0[i].address, step).await?;
        }
        Ok(())
    }

    async fn set(&self, i: usize, name: &str, value: &str) -> Result<(), String> {
        let set = format!("ALTER SYSTEM SET {name} = {}", quoted(value));
        self.run(i, &[set, "SELECT pg_reload_conf()".into()]).await
    }

    /// Whether each write on this server waits for a standby.
    ///
    /// # Errors
    /// Returns why it could not be changed.
    pub async fn set_synchronous(&self, i: usize, on: bool) -> Result<(), String> {
        let value = if on {
            self.synchronous()
        } else {
            String::new()
        };
        self.set(i, "synchronous_standby_names", &value).await?;
        for _ in 0..30 {
            if self.look(i).await?.synchronous == value {
                return Ok(());
            }
            tokio::time::sleep(LOOKS_EVERY).await;
        }
        Err(format!(
            "{}: synchronous_standby_names did not change",
            self.0[i].address
        ))
    }

    /// Cuts the standby off from its primary, so that this primary can confirm nothing with it.
    /// Ends the sessions of earlier leaders first: what they were about to do does not happen
    /// any more, see [`Self::follow`].
    ///
    /// # Errors
    /// Returns why that is not certain.
    pub async fn detach(&self, i: usize) -> Result<(), String> {
        // Not on a primary: there it would show a timeline that no standby has, see `mark`.
        let others = format!(
            "SELECT count(pg_terminate_backend(pid, 3000)) FROM pg_stat_activity \
             WHERE usename = '{ROLE}' AND application_name = '{SESSION}' \
             AND pid <> pg_backend_pid() AND pg_is_in_recovery()"
        );
        let set = "ALTER SYSTEM SET primary_conninfo = ''".to_string();
        self.run(i, &[others, set, "SELECT pg_reload_conf()".into()])
            .await?;
        let end = tokio::time::Instant::now() + LETS_GO_WITHIN;
        let mut conn = self.connect(i).await?;
        let sql = "SELECT pg_is_in_recovery(), current_setting('primary_conninfo') = '' AND \
                   NOT EXISTS (SELECT FROM pg_stat_wal_receiver)";
        let mut quiet = 0;
        while quiet < QUIET_LOOKS {
            if tokio::time::Instant::now() > end {
                return Err(format!(
                    "{} does not let go of its primary",
                    self.0[i].address
                ));
            }
            let asked = sqlx::query_as(sql).fetch_one(&mut conn);
            let (standby, free): (bool, bool) =
                soon(STEP_WITHIN, &self.0[i].address, asked).await?;
            if !standby {
                return Err(format!("{} is no standby", self.0[i].address));
            }
            quiet = if free { quiet + 1 } else { 0 };
            tokio::time::sleep(LOOKS_EVERY).await;
        }
        Ok(())
    }

    /// What a detached standby has, once it has applied everything that it got.
    ///
    /// # Errors
    /// Returns why that is not known.
    pub async fn has(&self, i: usize) -> Result<Has, String> {
        let end = tokio::time::Instant::now() + LETS_GO_WITHIN;
        let mut before = None;
        loop {
            let look = self.look(i).await?;
            if look.server.timeline.is_some() || !look.conninfo.is_empty() || look.receives {
                return Err(format!("{} is not detached", self.0[i].address));
            }
            let has = Has {
                timeline: look.marked,
                position: look.server.position,
            };
            if look.applied && before == Some(has) {
                return Ok(has);
            }
            before = look.applied.then_some(has);
            if tokio::time::Instant::now() > end {
                return Err(format!("{} still applies what it has", self.0[i].address));
            }
            tokio::time::sleep(LOOKS_EVERY * 3).await;
        }
    }

    /// Only a detached standby with the data of the primary with the timeline `base`.
    /// `allowed`: see [`Self::follow`].
    ///
    /// # Errors
    /// Returns why the standby may not have become the primary.
    pub async fn promote(
        &self,
        i: usize,
        base: i32,
        allowed: impl Future<Output = Result<(), String>>,
    ) -> Result<(), String> {
        let mut conn = self.connect(i).await?;
        allowed.await?;
        let sql = "SELECT CASE WHEN pg_is_in_recovery() \
                   AND current_setting('primary_conninfo') = '' \
                   AND (SELECT timeline FROM iris_switch.primary_server) = $1 \
                   THEN pg_promote(true, 30) END";
        let asked = sqlx::query_scalar::<_, Option<bool>>(sql)
            .bind(base)
            .fetch_one(&mut conn);
        let address = &self.0[i].address;
        match soon(PROMOTES_WITHIN, address, asked).await? {
            Some(true) => Ok(()),
            Some(false) => Err(format!("{address} has not become the primary yet")),
            None => Err(format!("{address} is not as it was when it was chosen")),
        }
    }

    /// What `standby` must be told to follow `primary`.
    #[must_use]
    pub fn conninfo(&self, standby: usize, about: &Look, primary: usize) -> String {
        let to = &self.0[primary];
        let name = &self.0[standby].name;
        conninfo((&to.ip, to.port), &about.passfile, name, about.version)
    }

    /// Lets a standby follow `primary`, which keeps for it what it still needs.
    ///
    /// `allowed` is awaited once there is a session on the standby. If this node was still the
    /// leader then, the next one ends this session in [`Self::detach`] before it does anything,
    /// so this cannot come too late, however long this node sleeps.
    ///
    /// # Errors
    /// Returns what could not be done.
    pub async fn follow(
        &self,
        standby: usize,
        about: &Look,
        primary: usize,
        allowed: impl Future<Output = Result<(), String>>,
    ) -> Result<(), String> {
        self.keep_for(standby, primary).await?;
        let to = quoted(&self.conninfo(standby, about, primary));
        let mut conn = self.connect(standby).await?;
        allowed.await?;
        for sql in [
            format!("ALTER SYSTEM SET primary_conninfo = {to}"),
            "SELECT pg_reload_conf()".into(),
        ] {
            let step = sqlx::query(&sql).execute(&mut conn);
            soon(STEP_WITHIN, &self.0[standby].address, step).await?;
        }
        Ok(())
    }

    /// Makes the slot of `standby` on `primary`.
    ///
    /// # Errors
    /// Returns why there is none.
    pub async fn keep_for(&self, standby: usize, primary: usize) -> Result<(), String> {
        let name = &self.0[standby].name;
        // The name has only letters, digits and `_`.
        let slot = format!(
            "SELECT pg_create_physical_replication_slot('{name}', true) WHERE NOT EXISTS \
             (SELECT FROM pg_replication_slots WHERE slot_name = '{name}')"
        );
        self.run(primary, &[slot]).await
    }

    /// Removes our slots of a server that is a standby now.
    ///
    /// # Errors
    /// Returns why some are left.
    pub async fn drop_slots(&self, i: usize) -> Result<(), String> {
        let drop = format!(
            "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots \
             WHERE starts_with(slot_name, '{PREFIX}') AND NOT active AND pg_is_in_recovery()"
        );
        self.run(i, &[drop]).await
    }

    /// Writes the timeline into the data of the primary, and waits until a standby has it. Only
    /// if one gets the changes, because otherwise this would wait there, also after the end of this call.
    /// `again`: also if it is there already, to see that a standby confirms.
    ///
    /// # Errors
    /// Returns why no standby has it yet.
    pub async fn mark(&self, i: usize, again: bool) -> Result<i32, String> {
        let look = self.look(i).await?;
        let address = &self.0[i].address;
        let timeline = look.server.timeline;
        let timeline = timeline.ok_or_else(|| format!("{address} is no primary"))?;
        if look.synchronous != self.synchronous() {
            return Err(format!("{address} does not wait for a standby"));
        }
        if look.marked == timeline && !again {
            return Ok(timeline);
        }
        let names = self.names();
        if !look.sends_to.iter().any(|n| names.contains(n)) {
            return Err(format!("no standby follows {address} yet"));
        }
        let mut conn = self.connect(i).await?;
        // One that waits goes on waiting after its caller has given up, and is enough.
        let waiting = format!(
            "SELECT EXISTS (SELECT FROM pg_stat_activity WHERE usename = '{ROLE}' \
             AND application_name = '{SESSION}' AND wait_event = 'SyncRep')"
        );
        let waiting = sqlx::query_scalar(&waiting).fetch_one(&mut conn);
        if soon(STEP_WITHIN, address, waiting).await? {
            return Err(format!("{address} still waits for a standby"));
        }
        let write = async {
            sqlx::query("SET synchronous_commit = on")
                .execute(&mut conn)
                .await?;
            let sql =
                "UPDATE iris_switch.primary_server SET timeline = $1 WHERE $2 OR timeline <> $1";
            sqlx::query(sql)
                .bind(timeline)
                .bind(again)
                .execute(&mut conn)
                .await
        };
        soon(STEP_WITHIN * 2, address, write).await?;
        let marked = self.look(i).await?.marked;
        if marked == timeline {
            return Ok(timeline);
        }
        Err(format!("{address} did not store its timeline"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_good_for_slots() {
        let of = |ip: &str| name_of(&ip.parse().unwrap());
        assert_eq!(of("10.0.0.11"), "iris_10_0_0_11");
        assert_eq!(of("fd00::1"), "iris_fd00__1");
        assert_ne!(of("10.0.0.1"), of("10.0.0.11"));
        let names = [of("10.0.0.1"), of("10.0.0.2")];
        assert_eq!(
            synchronous(&names),
            "ANY 1 (\"iris_10_0_0_1\", \"iris_10_0_0_2\")"
        );
    }

    #[test]
    fn a_standby_never_gets_the_password_in_its_settings() {
        let ip = "10.0.0.1".parse().unwrap();
        let text = conninfo((&ip, 5433), "/etc/x/iris.pgpass", "iris_a", 160_004);
        assert!(text.starts_with("host=10.0.0.1 port=5433 user=iris_replication passfile=/etc/x/"));
        assert!(text.ends_with(" require_auth=scram-sha-256"), "{text}");
        assert!(!text.contains("password="));
        let older = conninfo((&ip, 5433), "/x", "iris_a", 150_004);
        assert!(!older.contains("require_auth"));
        assert_eq!(quoted("a'b"), "'a''b'");
    }
}
