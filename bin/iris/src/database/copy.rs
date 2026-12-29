//! `standby`, `rejoin` and `repair`: this server gets the data of the primary.

use std::time::Duration;

use iris_db::follow::Server as Found;
use iris_db::switch::{conninfo, ONLY_SLOT};
use sqlx::{ConnectOptions, PgConnection};

use super::args::Action;
use super::context::Context;
use super::files::{following, is_detached, AT_LEAST};
use super::postgres::{Local, PASSFILE};
use super::setup::{listening, write_files};
use super::signals::{say, Signals};
use super::units;

const FOLLOWS_WITHIN: Duration = Duration::from_secs(120);
const SYSTEM: &str = "Database system identifier";
/// Free space beyond the size of the copy.
const RESERVE: u64 = 1 << 30;

/// What the primary has, and the standby must have too.
pub struct Needs {
    version: i64,
    bytes: u64,
    pub timescaledb: Option<String>,
    pub at_least: Vec<(&'static str, i64)>,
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
    let rejoin = matches!(c.options.action, Action::Rejoin | Action::Repair);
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
         WHERE slot_name = '{}'",
        c.slot(c.here()?)
    );
    let mut tries = 0;
    loop {
        match sqlx::query(&drop).execute(&mut conn).await {
            Ok(_) => return Ok(()),
            // The primary notices a moment later that the standby has stopped.
            Err(_) if tries < 10 => tries += 1,
            Err(e) => return Err(format!("this server still follows the primary: {e}")),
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

/// Makes the data in `folder` follow `primary` at the next start.
pub fn follow_at_start(
    c: &Context,
    local: &Local,
    folder: &str,
    primary: usize,
) -> Result<(), String> {
    if c.three() {
        let version = local.version.parse::<i32>().unwrap_or(0) * 10_000;
        let to = (&c.ips[primary], c.servers[primary].options.get_port());
        let to = conninfo(to, &local.config(PASSFILE), c.slot(c.here()?), version);
        let text = following(&local.auto_conf(folder)?, &to);
        local.write_auto_conf(folder, &text)?;
    }
    local.mark_as_standby(folder)
}

/// A server that follows already gets the settings that three servers need.
async fn renew(c: &Context, local: &Local, here: usize, primary: usize) -> Result<bool, String> {
    let address = &c.servers[primary].address;
    if !c.three() {
        println!("Nothing to do: this server follows {address}");
        return Ok(true);
    }
    if !c.agreed(&[
        "write the settings for three servers".into(),
        "restart PostgreSQL here: Iris goes on with the primary".into(),
        "let Iris repair the database server on this node".into(),
    ])? {
        return Ok(true);
    }
    let _signals = Signals::ignore()?;
    let (listen, _) = listening(local, c.ips[here]);
    let needs = needs(c, primary).await?;
    write_files(c, local, listen, primary, Some(&needs))?;
    units::install(&c.options)?;
    c.all.keep_for(here, primary).await?;
    local.stop()?;
    if let Err(problem) = fenced(c, local, true).await {
        local.start()?;
        return Err(problem);
    }
    follow_at_start(c, local, &local.data, primary)?;
    local.start()?;
    if !follows(local).await {
        return Err("this server does not follow the primary: see /var/log/postgresql".into());
    }
    // The one that it had before.
    let old = format!(
        "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots \
         WHERE slot_name = '{ONLY_SLOT}' AND NOT active"
    );
    let mut there = c.login(primary).await?;
    let dropped = sqlx::query(&old).execute(&mut there).await;
    dropped.map_err(|e| format!("the slot {ONLY_SLOT} on {address}: {e}"))?;
    say!("✓ this server follows {address}");
    Ok(true)
}

/// Whether this stopped server was cut off for a switch. If it followed the primary now, that
/// one could confirm changes that the next one lacks.
async fn fenced(c: &Context, local: &Local, is_standby: bool) -> Result<(), String> {
    if !is_standby || !is_detached(&local.auto_conf(&local.data)?) {
        return Ok(());
    }
    // Without the automatic switch nobody else connects it.
    if c.decisions().await.is_none_or(|d| d.auto) {
        return Err("the database is being switched: Iris connects this server afterwards".into());
    }
    Ok(())
}

/// Fetches only what differs. `false` if everything has to be copied.
async fn rewind(c: &Context, local: &Local, primary: usize) -> Result<bool, String> {
    let on = |field: &str, good: fn(&str) -> bool| local.control(field).is_ok_and(|v| good(&v));
    let hints = on("wal_log_hints setting", |v| v == "on")
        || on("Data page checksum version", |v| v != "0");
    if !c.three() || local.is_mixed() || !hints {
        return Ok(false);
    }
    let address = c.ips[primary].to_string();
    let port = c.servers[primary].options.get_port();
    if let Err(problem) = local.rewind((&address, port)) {
        say!("! {problem}");
        return Ok(false);
    }
    c.all.keep_for(c.here()?, primary).await?;
    follow_at_start(c, local, &local.data, primary)?;
    local.start()?;
    if follows(local).await {
        return Ok(true);
    }
    say!("! it does not follow the primary with this data");
    local.stop()?;
    Ok(false)
}

/// `standby` and `rejoin`: the data of the primary.
pub async fn copy(c: &Context) -> Result<bool, String> {
    let here = c.here()?;
    let local = Local::find(c.servers[here].options.get_port())?;
    let view = c.view().await?;
    let primary = view.primary()?;
    if primary == here {
        return Err("this server is the current primary, and stays it".into());
    }
    let address = &c.servers[primary].address;
    let at = view.found[primary].clone().ok_or("the primary is gone")?;
    let new = format!("{}.iris-new", local.data);
    local.end_swap(&new)?;
    let present = present(c, &local, &at)?;
    let runs = local.answers();
    let is_standby = runs && local.sql("SELECT pg_is_in_recovery()")? == "t";
    let streaming = "SELECT count(*) FROM pg_stat_wal_receiver WHERE status = 'streaming'";
    if is_standby && matches!(present, Present::Outdated) && local.sql(streaming)? == "1" {
        if c.options.action == Action::Repair {
            return Ok(true);
        }
        return renew(c, &local, here, primary).await;
    }
    let needs = needs(c, primary).await?;
    let space = fits(&local, &needs);
    // Maybe the differences are enough.
    let less = c.three() && present == Present::Outdated && !local.is_mixed();
    if !less {
        space.clone()?;
    }
    local.check_folder()?;
    c.login(primary).await.map_err(|e| {
        format!("{e}\n  Was `sudo iris database prepare` run there, and is the port open?")
    })?;

    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let old = format!("{}.before-iris-{stamp}", local.data);
    let last = match present {
        Present::Outdated => format!(
            "remove the present data in {} once the copy works",
            local.data
        ),
        Present::Other => format!("keep the present data as {old}"),
    };
    let what = if less {
        format!("fetch what differs from {address}, or copy everything if that is not enough")
    } else {
        format!("copy {} MB from {address}", needs.bytes >> 20)
    };
    let mut plan = vec![
        format!("{what}. {address} goes on working"),
        "stop PostgreSQL here, and start it as the standby".into(),
        last,
    ];
    if c.three() && c.options.action != Action::Repair {
        plan.push("let Iris repair the database server on this node".into());
    }
    if !c.agreed(&plan)? {
        return Ok(true);
    }
    let _signals = Signals::ignore()?;
    let (listen, _) = listening(&local, c.ips[here]);
    if c.three() && c.options.action != Action::Repair {
        units::install(&c.options)?;
    }
    if is_standby || less {
        local.stop()?;
        let was_standby = local
            .control("Database cluster state")?
            .contains("recovery");
        if let Err(problem) = fenced(c, &local, was_standby).await {
            local.start()?;
            return Err(problem);
        }
    }
    if less && rewind(c, &local, primary).await? {
        say!("✓ fetched the differences; this server follows {address}");
        return Ok(true);
    }
    // Data that is a mix of two servers must not be started again.
    let runs = runs && !local.is_mixed();
    let copied = match space {
        Ok(()) => make_copy(c, &local, &new, primary, listen, &needs).await,
        Err(problem) => Err(problem),
    };
    let swapped = copied.and_then(|()| swap(&local, &new, &old));
    if let Err(problem) = swapped {
        return Err(undo(c, &local, &new, runs, primary, &problem).await);
    }
    local.unmix()?;
    let started = local.start();
    if started.is_err() || !follows(&local).await {
        let why = started.err();
        let why = why.unwrap_or("it does not follow the primary yet".into());
        return Err(format!(
            "{why}\n  The new copy is in place; see /var/log/postgresql. The earlier data is \
             kept in {old}"
        ));
    }
    say!("✓ this server follows {address}");
    if present == Present::Outdated {
        local.remove(&old)?;
        say!("✓ removed the outdated data");
    }
    Ok(true)
}

/// What Iris starts through systemd when the server on this node does not follow. As root, so
/// nothing is taken from the caller, and everything is checked again.
pub async fn repair(c: &Context) -> Result<bool, String> {
    let here = c.here()?;
    let now = c.decisions().await;
    let now = now.ok_or("fewer than half of the Iris nodes answer")?;
    if !c.three() || !now.auto {
        return Err("the automatic switch is off: use `sudo iris database rejoin`".into());
    }
    let view = c.view().await?;
    if !view.enough_nodes() {
        return Err("fewer than half of the Iris nodes answer".into());
    }
    let primary = view.primary()?;
    if now
        .pending()
        .is_some_and(|p| p != c.servers[primary].address)
    {
        return Err("the database is being switched".into());
    }
    let local = Local::find(c.servers[here].options.get_port())?;
    if !local.is_mixed() && local.was_stopped() {
        return Err("somebody has stopped PostgreSQL on this server, so it stays off".into());
    }
    copy(c).await
}

/// A copy in `new` that can only start as a standby. The present data is not touched.
async fn make_copy(
    c: &Context,
    local: &Local,
    new: &str,
    primary: usize,
    listen: Option<String>,
    needs: &Needs,
) -> Result<(), String> {
    // Of a run that was interrupted.
    local.remove(new)?;
    drop_slot(c, primary).await?;
    write_files(c, local, listen, primary, Some(needs))?;
    say!("… copying");
    let address = c.ips[primary].to_string();
    let port = c.servers[primary].options.get_port();
    local.copy((&address, port), c.slot(c.here()?), new)?;
    follow_at_start(c, local, new, primary)?;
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
             `SELECT pg_drop_replication_slot('{}')` there: {e}",
            c.here().map(|i| c.slot(i)).unwrap_or_default()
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
