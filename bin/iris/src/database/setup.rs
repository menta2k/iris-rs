//! `prepare`, `standby` and `rejoin`.

use std::net::IpAddr;
use std::time::Duration;

use iris_db::follow::Server as Found;
use sqlx::{ConnectOptions, PgConnection};

use super::args::Action;
use super::context::Context;
use super::files::{
    access, kept, listen, passfile, settings, Settings, AT_LEAST, MAX_KEPT_WAL, ROLE, SLOT,
};
use super::postgres::{Local, PASSFILE};
use super::signals::{say, Signals};

const OLDEST_VERSION: i64 = 130_000;
const FOLLOWS_WITHIN: Duration = Duration::from_secs(120);
const SETTINGS: &str = "conf.d/iris.conf";
const SYSTEM: &str = "Database system identifier";
/// Free space beyond the size of the copy.
const RESERVE: u64 = 1 << 30;

fn login(c: &Context, server: usize) -> Result<(&str, &str), String> {
    let o = &c.servers[server].options;
    let user = o.get_username();
    Ok((user, o.get_database().unwrap_or(user)))
}

/// Writes the settings, the password and the access. Gives the earlier `pg_hba.conf`.
fn write_files(
    c: &Context,
    local: &Local,
    listen: Option<String>,
    needs: Option<&Needs>,
) -> Result<String, String> {
    let (here, other) = c.both()?;
    let hba = local.config("pg_hba.conf");
    let before = local.read(&hba)?;
    let text = access(&before, login(c, here)?, &c.ips, &c.nodes)?;
    let password = local.config(PASSFILE);
    let file = local.config(SETTINGS);
    let present = local.read(&file).unwrap_or_default();
    local.write(&password, &passfile(&c.password))?;
    let new = settings(&Settings {
        other: (c.ips[other], c.servers[other].options.get_port()),
        passfile: &password,
        listen,
        require_scram: local.version.parse::<u32>().is_ok_and(|v| v >= 16),
        keep: if needs.is_some() {
            vec![]
        } else {
            kept(&present)
        },
        at_least: needs.map(|n| n.at_least.clone()).unwrap_or_default(),
        timescaledb: needs.is_some_and(|n| n.timescaledb.is_some()),
    });
    local.write(&file, &new)?;
    local.write(&hba, &text)?;
    say!("✓ wrote {SETTINGS}, {PASSFILE} and pg_hba.conf");
    Ok(before)
}

/// `listen_addresses` for our file, and whether PostgreSQL listens there already.
fn listening(local: &Local, ip: IpAddr) -> (Option<String>, bool) {
    let present = local.sql("SHOW listen_addresses");
    let present = present.unwrap_or_else(|_| "localhost".into());
    match listen(&present, ip) {
        Some(more) => (Some(more), false),
        None => {
            // Maybe only because of our file: then it stays there.
            let file = local.read(&local.config(SETTINGS)).unwrap_or_default();
            (file.contains("listen_addresses").then_some(present), true)
        }
    }
}

pub async fn prepare(c: &Context) -> Result<bool, String> {
    let (here, other) = c.both()?;
    let local = Local::find(c.servers[here].options.get_port())?;
    if !local.answers() {
        return Err("PostgreSQL does not run here".into());
    }
    if local.sql("SELECT pg_is_in_recovery()")? == "t" {
        return Err("this server is a standby: run `prepare` on the primary".into());
    }
    if let Ok(primary) = c.view().await?.primary() {
        if primary != here {
            return Err(format!(
                "{} is the primary; this server is outdated: use `rejoin`",
                c.servers[primary].address
            ));
        }
    }
    let version = local.sql("SHOW server_version_num")?;
    if version.parse::<i64>().unwrap_or(0) < OLDEST_VERSION {
        return Err("PostgreSQL 13 or later is needed".into());
    }
    if local.sql("SHOW wal_level")? == "minimal" {
        return Err("set wal_level = replica in postgresql.conf and restart PostgreSQL".into());
    }
    let (listen, reached) = listening(&local, c.ips[here]);
    let list = |ips: &[IpAddr]| {
        let all: Vec<_> = ips.iter().map(ToString::to_string).collect();
        all.join(", ")
    };
    let mut plan = vec![
        format!("make the role {ROLE}, which may only replicate and promote"),
        format!("let {} copy everything in this PostgreSQL", list(&c.ips)),
        format!("let {} use the database of Iris", list(&c.nodes)),
        "keep up to 10 GB of changes for the standby while it is away".into(),
    ];
    if !reached {
        plan.push(if c.options.restart {
            "make PostgreSQL listen on the network, and restart it: Iris waits meanwhile".into()
        } else {
            "make PostgreSQL listen on the network after its next restart".into()
        });
    }
    if !c.agreed(&plan)? {
        return Ok(true);
    }
    local.sql(&format!(
        "DO $$ BEGIN IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '{ROLE}') THEN \
         CREATE ROLE {ROLE}; END IF; END $$;\n\
         ALTER ROLE {ROLE} WITH LOGIN REPLICATION PASSWORD '{}';\n\
         GRANT EXECUTE ON FUNCTION pg_promote(boolean, integer) TO {ROLE};",
        c.password
    ))?;
    println!("✓ made the role {ROLE}");
    let before = write_files(c, &local, listen, None)?;
    let wrong = "SELECT coalesce(string_agg(error, '; '), '') FROM pg_hba_file_rules \
                 WHERE error IS NOT NULL";
    let wrong = local.sql(wrong)?;
    if !wrong.is_empty() {
        local.write(&local.config("pg_hba.conf"), &before)?;
        return Err(format!(
            "pg_hba.conf has a mistake, so it was left as it was: {wrong}"
        ));
    }
    if !reached && c.options.restart {
        local.restart()?;
        println!("✓ restarted PostgreSQL");
    } else {
        local.sql("SELECT pg_reload_conf()")?;
        // It reads the files a moment later.
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    if local.sql("SHOW max_slot_wal_keep_size")? != MAX_KEPT_WAL {
        return Err(format!(
            "PostgreSQL does not read {}: add include_dir = 'conf.d' to postgresql.conf, and \
             see that ALTER SYSTEM does not set max_slot_wal_keep_size",
            local.config(SETTINGS)
        ));
    }
    if !reached && !c.options.restart {
        println!(
            "! PostgreSQL does not listen on the network yet. Restart it, or run this again with \
             --restart"
        );
        return Ok(false);
    }
    c.login(here).await?;
    println!(
        "✓ the standby can connect\n\nNow, on {}: sudo iris database standby",
        c.servers[other].address
    );
    Ok(true)
}

/// What the primary has, and the standby must have too.
struct Needs {
    version: i64,
    bytes: u64,
    timescaledb: Option<String>,
    at_least: Vec<(&'static str, i64)>,
}

async fn needs(c: &Context, primary: usize) -> Result<Needs, String> {
    let failed = |e: sqlx::Error| format!("{}: {e}", c.servers[primary].address);
    let mut conn = c.servers[primary].options.connect().await.map_err(failed)?;
    async fn number(conn: &mut PgConnection, name: &str) -> Result<i64, sqlx::Error> {
        let sql = "SELECT current_setting($1)::bigint";
        sqlx::query_scalar(sql).bind(name).fetch_one(conn).await
    }
    let mut at_least = vec![];
    for name in AT_LEAST {
        at_least.push((name, number(&mut conn, name).await.map_err(failed)?));
    }
    let bytes: i64 = sqlx::query_scalar("SELECT pg_database_size(current_database())")
        .fetch_one(&mut conn)
        .await
        .map_err(failed)?;
    let version = "SELECT extversion FROM pg_extension WHERE extname = 'timescaledb'";
    Ok(Needs {
        version: number(&mut conn, "server_version_num")
            .await
            .map_err(failed)?,
        bytes: bytes.unsigned_abs(),
        timescaledb: sqlx::query_scalar(version)
            .fetch_optional(&mut conn)
            .await
            .map_err(failed)?,
        at_least,
    })
}

fn fits(local: &Local, needs: &Needs) -> Result<(), String> {
    let major = (needs.version / 10_000).to_string();
    if local.version != major {
        return Err(format!(
            "the primary has PostgreSQL {major}, but here is {}: install the same",
            local.version
        ));
    }
    if let Some(version) = &needs.timescaledb {
        if !local.has_library(&format!("timescaledb-{version}.so")) {
            return Err(format!(
                "the primary uses TimescaleDB {version}: install the same version here"
            ));
        }
    }
    let disk = rustix::fs::statvfs(local.data.as_str())
        .map_err(|e| format!("the free space of {}: {e}", local.data))?;
    let free = disk.f_bavail * disk.f_frsize;
    let wanted = needs.bytes + needs.bytes / 5 + RESERVE;
    if free < wanted {
        return Err(format!(
            "{} GB are free, but the copy needs {} GB beside the present data",
            free >> 30,
            (wanted >> 30) + 1
        ));
    }
    Ok(())
}

/// What happens with the present data.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Present {
    /// An older copy of the same database: goes when the new one works.
    Outdated,
    /// Something else: stays in another folder.
    Other,
}

/// `state` and `timeline` of the files here, `current` of the primary.
fn judge(
    rejoin: bool,
    same: bool,
    state: &str,
    timeline: i32,
    current: i32,
) -> Result<Present, String> {
    let standby = state.contains("recovery") && !state.contains("crash");
    if !same {
        if rejoin {
            return Err("PostgreSQL here has no copy of this database: use `standby`".into());
        }
        return Ok(Present::Other);
    }
    // Also a server that was cloned has the same identifier.
    if !standby && !rejoin {
        return Ok(Present::Other);
    }
    if timeline > current || (!standby && timeline == current) {
        return Err(
            "the data here is not older than that of the primary, so it is not removed. If it \
             may go, use `standby --replace`, which keeps it in another folder"
                .into(),
        );
    }
    Ok(Present::Outdated)
}

fn present(c: &Context, local: &Local, primary: &Found) -> Result<Present, String> {
    let state = local.control("Database cluster state")?;
    let timeline = local.control("Latest checkpoint's TimeLineID")?;
    let timeline = timeline.parse().map_err(|_| "its timeline is not known")?;
    let same = local.control(SYSTEM)? == primary.system;
    let rejoin = c.options.action == Action::Rejoin;
    let current = primary.timeline.ok_or("the primary is gone")?;
    let present = if c.options.replace {
        Present::Other
    } else {
        judge(rejoin, same, &state, timeline, current)?
    };
    if present == Present::Outdated || c.options.replace {
        return Ok(present);
    }
    let own = "SELECT coalesce(string_agg(datname, ', '), '') FROM pg_database \
               WHERE NOT datistemplate AND datname <> 'postgres'";
    let own = local.sql(own);
    let own = own.unwrap_or("unknown ones, because it does not run".into());
    if !own.is_empty() {
        return Err(format!(
            "PostgreSQL here already holds databases: {own}. If this is the old primary, use \
             `rejoin`. With --replace they are moved to another folder, and are not available then"
        ));
    }
    Ok(Present::Other)
}

/// Removes the slot, which a new copy makes again.
async fn drop_slot(c: &Context, primary: usize) -> Result<(), String> {
    let mut conn = c.login(primary).await?;
    let drop = format!(
        "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots \
         WHERE slot_name = '{SLOT}'"
    );
    let mut tries = 0;
    loop {
        match sqlx::query(&drop).execute(&mut conn).await {
            Ok(_) => return Ok(()),
            // The primary notices a moment later that the standby has stopped.
            Err(_) if tries < 10 => tries += 1,
            Err(e) => return Err(format!("a standby still follows the primary: {e}")),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Waits until the local standby gets the changes of the primary.
pub async fn follows(local: &Local) -> bool {
    let end = tokio::time::Instant::now() + FOLLOWS_WITHIN;
    let sql = "SELECT count(*) FROM pg_stat_wal_receiver WHERE status = 'streaming'";
    while tokio::time::Instant::now() < end {
        if local.sql(sql).is_ok_and(|n| n == "1") {
            return true;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    false
}

/// `standby` and `rejoin`: a fresh copy of the primary.
pub async fn copy(c: &Context) -> Result<bool, String> {
    let (here, other) = c.both()?;
    let local = Local::find(c.servers[here].options.get_port())?;
    let view = c.view().await?;
    if view.primary()? != other {
        return Err("this server is the current primary, and stays it".into());
    }
    let primary = view.found[other].clone().ok_or("the primary is gone")?;
    let present = present(c, &local, &primary)?;
    let runs = local.answers();
    let is_standby = runs && local.sql("SELECT pg_is_in_recovery()")? == "t";
    let streaming = "SELECT count(*) FROM pg_stat_wal_receiver WHERE status = 'streaming'";
    if is_standby && matches!(present, Present::Outdated) && local.sql(streaming)? == "1" {
        println!(
            "Nothing to do: this server follows {}",
            c.servers[other].address
        );
        return Ok(true);
    }
    let needs = needs(c, other).await?;
    fits(&local, &needs)?;
    local.check_folder()?;
    c.login(other).await.map_err(|e| {
        format!("{e}\n  Was `sudo iris database prepare` run there, and is the port open?")
    })?;

    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let (new, old) = (
        format!("{}.iris-new", local.data),
        format!("{}.before-iris-{stamp}", local.data),
    );
    let last = match present {
        Present::Outdated => format!(
            "remove the present data in {} once the copy works",
            local.data
        ),
        Present::Other => format!("keep the present data as {old}"),
    };
    if !c.agreed(&[
        format!(
            "copy {} MB from {}, which goes on working",
            needs.bytes >> 20,
            c.servers[other].address
        ),
        "stop PostgreSQL here, and start it with the copy as the standby".into(),
        last,
    ])? {
        return Ok(true);
    }
    let _signals = Signals::ignore()?;
    let (listen, _) = listening(&local, c.ips[here]);
    let copied = make_copy(c, &local, &new, is_standby, listen, &needs).await;
    let swapped = copied.and_then(|()| swap(&local, &new, &old));
    if let Err(problem) = swapped {
        return Err(undo(c, &local, &new, runs, other, &problem).await);
    }
    let started = local.start();
    if started.is_err() || !follows(&local).await {
        let why = started.err();
        let why = why.unwrap_or("it does not follow the primary yet".into());
        return Err(format!(
            "{why}\n  The new copy is in place; see /var/log/postgresql. The earlier data is \
             kept in {old}"
        ));
    }
    say!("✓ this server follows {}", c.servers[other].address);
    if present == Present::Outdated {
        local.remove(&old)?;
        say!("✓ removed the outdated data");
    }
    Ok(true)
}

/// A copy in `new` that can only start as a standby. The present data is not touched.
async fn make_copy(
    c: &Context,
    local: &Local,
    new: &str,
    is_standby: bool,
    listen: Option<String>,
    needs: &Needs,
) -> Result<(), String> {
    let (_, other) = c.both()?;
    if is_standby {
        local.stop()?;
    }
    // Of a run that was interrupted.
    local.remove(new)?;
    drop_slot(c, other).await?;
    write_files(c, local, listen, Some(needs))?;
    say!("… copying");
    let address = c.ips[other].to_string();
    local.copy((&address, c.servers[other].options.get_port()), new)?;
    local.mark_as_standby(new)?;
    say!("✓ copied");
    Ok(())
}

fn swap(local: &Local, new: &str, old: &str) -> Result<(), String> {
    local.stop()?;
    local.rename(&local.data, old)?;
    local.rename(new, &local.data).map_err(|problem| {
        let back = local.rename(old, &local.data);
        let back = back.map_or_else(
            |e| format!("; the data is in {old}: {e}"),
            |()| String::new(),
        );
        format!("{problem}{back}")
    })
}

/// After a failure before the new copy was in place.
async fn undo(
    c: &Context,
    local: &Local,
    new: &str,
    ran: bool,
    primary: usize,
    problem: &str,
) -> String {
    let mut text = format!("{problem}\n  Nothing was replaced.");
    if !ran {
        text += " PostgreSQL stays off here, as before.";
    } else if !local.answers() {
        text += &match local.start() {
            Ok(()) => " PostgreSQL runs here as before.".to_string(),
            Err(e) => format!(" PostgreSQL is off here, and does not start: {e}"),
        };
    }
    if let Err(e) = local.remove(new) {
        text += &format!("\n  {new} can be removed: {e}");
    }
    if let Err(e) = drop_slot(c, primary).await {
        text += &format!(
            "\n  The primary keeps up to 10 GB for this server until the next try or until \
             `SELECT pg_drop_replication_slot('{SLOT}')` there: {e}"
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_older_data_of_the_same_database_is_removed() {
        let of = |rejoin, same, state, timeline| judge(rejoin, same, state, timeline, 2).ok();
        let (primary, off, standby) = ("in production", "shut down", "in archive recovery");
        assert!(of(true, true, primary, 1) == Some(Present::Outdated));
        assert!(of(true, true, off, 1) == Some(Present::Outdated));
        assert!(of(true, true, standby, 2) == Some(Present::Outdated));
        assert!(of(false, true, "shut down in recovery", 2) == Some(Present::Outdated));
        // As new as the primary, or newer.
        assert!(of(true, true, primary, 2).is_none());
        assert!(of(true, true, "in crash recovery", 2).is_none());
        assert!(of(true, true, standby, 3).is_none());
        // Another database, or a server that was cloned.
        assert!(of(true, false, off, 1).is_none());
        assert!(of(false, false, off, 1) == Some(Present::Other));
        assert!(of(false, true, primary, 1) == Some(Present::Other));
    }
}
