//! `status`, `promote` and `switchover`.

use std::time::Duration;

use iris_db::follow::Server as Found;

use super::auto;
use super::context::{Context, View};
use super::copy::{follow_at_start, follows};
use super::files::position;
use super::postgres::Local;
use super::signals::{say, Signals};

const PROMOTES_WITHIN: Duration = Duration::from_secs(60);
/// With more, the primary would be stopped for long.
const MOST_BEHIND: i64 = 64 << 20;
/// `insufficient_privilege`.
const NO_RIGHT: &str = "42501";

fn megabytes(bytes: i64) -> i64 {
    bytes.max(0) >> 20
}

fn tell(c: &Context, view: &View) {
    let primary = view.primary();
    let at = primary.as_ref().ok().and_then(|p| view.found[*p].as_ref());
    for (i, server) in c.servers.iter().enumerate() {
        let (sign, text) = match (&view.found[i], &primary) {
            (None, _) => ("✗", "no answer".into()),
            (Some(_), Ok(p)) if *p == i => ("✓", "primary".into()),
            (Some(s), _) if s.timeline.is_some() => (
                "✗",
                "outdated: it was the primary before. Iris ignores it".into(),
            ),
            (Some(s), _) => match at.map(|p| p.position - s.position) {
                Some(b) if b > MOST_BEHIND => ("✗", format!("standby, {} MB behind", megabytes(b))),
                Some(_) => ("✓", "standby, it has all recent changes".into()),
                None => ("✓", "standby, without a primary".into()),
            },
        };
        println!("{sign} {}: {text}", server.address);
    }
}

/// What to do while only standbys answer, if Iris switches by itself: not `promote`.
fn advice(switching_to: Option<&str>, standbys: usize) -> String {
    match switching_to {
        Some(server) => format!(
            "Iris is making {server} the primary: wait, this takes about a minute. Do not run \
             `promote`"
        ),
        None if standbys > 1 => {
            "Iris chooses a new primary by itself: wait, this takes about a minute. Do not run \
             `promote`"
                .into()
        }
        None => "Iris switches only if both other servers answer: start one of those that do \
                 not. If they are lost, run `sudo iris database auto off --force`, then \
                 `promote` on the server that is left"
            .into(),
    }
}

pub async fn status(c: &Context) -> Result<bool, String> {
    let view = c.view().await?;
    tell(c, &view);
    for (name, answer) in &view.answers {
        if answer.is_none() {
            println!("! the Iris node {name} does not answer");
        }
    }
    let decisions = if c.three() { c.decisions().await } else { None };
    if c.three() {
        match &decisions {
            None => println!("! it is not known whether the automatic switch is on"),
            Some(d) => match d.pending() {
                Some(server) => println!("! the database is being switched to {server}"),
                None if d.auto => println!("✓ the automatic switch is on"),
                None => println!("  the automatic switch is off"),
            },
        }
    }
    let standbys = view.found.iter().flatten();
    if standbys.clone().all(|s| s.timeline.is_none()) && standbys.clone().next().is_some() {
        if let Some(d) = decisions.filter(|d| d.auto) {
            return Err(advice(d.pending(), standbys.count()));
        }
    }
    let primary = view.primary()?;
    let others = view.found.iter().enumerate().filter(|(i, _)| *i != primary);
    let follows = |s: &Option<Found>| s.as_ref().is_some_and(|s| s.timeline.is_none());
    Ok(others.map(|(_, s)| s).all(follows))
}

/// Why it is not safe to promote this server.
fn danger(c: &Context, view: &View, others: &[usize]) -> Option<String> {
    let works = |i: &&usize| {
        let current = view.found[**i].as_ref().and_then(|s| s.timeline);
        current.is_some_and(|t| t >= view.known)
    };
    if let Some(i) = others.iter().find(works) {
        let address = &c.servers[*i].address;
        return Some(format!(
            "{address} still works as the primary. To swap both, run `sudo iris database \
             switchover` there"
        ));
    }
    let sees = |(name, a): &(String, Option<iris_cluster::database::PeerAnswer>)| {
        let reaches = a.as_ref()?.reaches?;
        (reaches >= view.known).then(|| name.clone())
    };
    if let Some(name) = view.answers.iter().find_map(sees) {
        return Some(format!(
            "the Iris node {name} still reaches a primary. If it was lost just now, wait 15 \
             seconds"
        ));
    }
    if !view.enough_nodes() {
        return Some(
            "fewer than half of the Iris nodes answer, so maybe only this node is cut off".into(),
        );
    }
    None
}

async fn until_primary(c: &Context, server: usize) -> Option<Found> {
    let end = tokio::time::Instant::now() + PROMOTES_WITHIN;
    while tokio::time::Instant::now() < end {
        if let Some(found) = c.probe(server).await.filter(|s| s.timeline.is_some()) {
            return Some(found);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    None
}

pub async fn promote(c: &Context) -> Result<bool, String> {
    let here = c.here()?;
    let others = c.others()?;
    if c.three() && c.decisions().await.is_some_and(|d| d.auto) {
        return Err(
            "Iris switches by itself. To do it yourself, turn that off first: `sudo iris \
                    database auto off --force`"
                .into(),
        );
    }
    let local = Local::find(c.servers[here].options.get_port())?;
    if !local.answers() {
        return Err("PostgreSQL does not run here".into());
    }
    let view = c.view().await?;
    let is_primary = local.sql("SELECT pg_is_in_recovery()")? == "f";
    if view.found[here].is_none() {
        return Err("this server has no copy of the database of Iris: use `standby`".into());
    }
    let newest = view.found[here].as_ref().and_then(|s| s.timeline) == Some(view.known);
    if is_primary && !newest {
        return Err("this server is an outdated primary: use `sudo iris database rejoin`".into());
    }
    let danger = danger(c, &view, &others);
    let names: Vec<&str> = others
        .iter()
        .map(|i| c.servers[*i].address.as_str())
        .collect();
    let names = names.join(" and ");
    if let Some(danger) = &danger {
        if !c.options.force {
            return Err(format!(
                "{danger}.\n  With --force it is done anyway. If both work as primary then, what \
                 was written to one of them is lost"
            ));
        }
        println!("! {danger}");
    }
    let mut plan = vec![];
    if is_primary {
        plan.push("confirm this server as the primary: it is one already".into());
    } else {
        let last =
            local.sql("SELECT coalesce(pg_last_xact_replay_timestamp()::text, 'unknown')")?;
        plan.push(format!(
            "make this server the primary. Its last change is from {last}"
        ));
        plan.push(if c.three() {
            format!("let {names} follow this server, if it is a standby that answers")
        } else {
            format!("leave {names} out until `rejoin` was run there")
        });
    }
    if !c.agreed(&plan)? {
        return Ok(true);
    }
    if c.three() {
        // Nothing may follow yet, so no write could be confirmed.
        local.sql("ALTER SYSTEM SET synchronous_standby_names = ''")?;
        local.sql("SELECT pg_reload_conf()")?;
    }
    if !is_primary {
        local.sql("SELECT pg_promote(true, 60)")?;
    }
    let found = until_primary(c, here)
        .await
        .ok_or("PostgreSQL did not become the primary: see /var/log/postgresql")?;
    c.announce(&found, true).await.map_err(|e| {
        format!("this server is the primary now, but Iris could not store it: {e}. Run this again")
    })?;
    if c.three() {
        println!("✓ {} is the primary", c.servers[here].address);
        others_follow(c, here).await;
        return Ok(true);
    }
    println!(
        "✓ {} is the primary. Iris uses it within seconds\n\nThere is no standby now. When {names} \
         answers again, run there: sudo iris database rejoin",
        c.servers[here].address
    );
    Ok(true)
}

/// Waits until the standby has everything that the stopped primary wrote.
async fn has_all(c: &Context, local: &Local, standby: usize) -> Result<(), String> {
    if local.control("Database cluster state")? != "shut down" {
        return Err("PostgreSQL did not stop cleanly".into());
    }
    let last = local.control("Latest checkpoint location")?;
    let last = position(&last).ok_or("the last position is not known")?;
    for _ in 0..30 {
        if c.probe(standby).await.is_some_and(|s| s.position > last) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Err("the standby did not get the last changes".into())
}

/// Starts the primary again after a failure, which is safe only while the other one has not
/// become the primary.
fn go_back(local: &Local, problem: &str) -> String {
    match local.start() {
        Ok(()) => format!("{problem}. Nothing was swapped; this server is the primary again"),
        Err(e) => format!("{problem}. This server could not be started again: {e}"),
    }
}

/// The standby with the most data.
fn best(view: &View, others: &[usize]) -> Result<usize, String> {
    let position = |i: &usize| {
        let standby = view.found[*i].as_ref().filter(|s| s.timeline.is_none())?;
        Some((standby.position, *i))
    };
    let best = others.iter().filter_map(position).max();
    best.map(|(_, i)| i).ok_or("no standby answers".into())
}

pub async fn switchover(c: &Context) -> Result<bool, String> {
    if c.three() {
        let now = c.decisions().await;
        let now = now.ok_or("fewer than half of the Iris nodes answer")?;
        if now.auto {
            return auto::switchover(c, now.number).await;
        }
    }
    let here = c.here()?;
    let local = Local::find(c.servers[here].options.get_port())?;
    let view = c.view().await?;
    let primary = view.primary()?;
    if primary != here {
        return Err(format!(
            "{} is the primary: run `switchover` there",
            c.servers[primary].address
        ));
    }
    let other = best(&view, &c.others()?)?;
    let (Some(own), Some(standby)) = (&view.found[here], &view.found[other]) else {
        return Err("the standby does not answer".into());
    };
    let streaming = format!(
        "SELECT count(*) FROM pg_stat_replication WHERE state = 'streaming' \
         AND application_name = '{}'",
        c.slot(other)
    );
    let behind = own.position - standby.position;
    if local.sql(&streaming)? != "1" || behind > MOST_BEHIND {
        return Err(
            "the standby does not follow closely enough: see `iris database status`".into(),
        );
    }
    if !view.enough_nodes() {
        return Err("fewer than half of the Iris nodes answer".into());
    }
    // Everything that can fail is tried before anything stops.
    let mut there = c.login(other).await?;
    let settings = local.config("conf.d/iris.conf");
    if !local.read(&settings)?.contains("primary_slot_name") {
        return Err("run `sudo iris database prepare` first".into());
    }
    if !c.agreed(&[
        "stop PostgreSQL here: Iris waits for some seconds, mail goes on".into(),
        format!(
            "make {} the primary, once it has everything",
            c.servers[other].address
        ),
        "start PostgreSQL here as the standby".into(),
    ])? {
        return Ok(true);
    }
    let _signals = Signals::ignore()?;
    // The question may have waited for long.
    let view = c.view().await?;
    let standby = view.found[other].as_ref();
    if view.primary()? != here || !standby.is_some_and(|s| s.timeline.is_none()) {
        return Err("the servers have changed meanwhile: nothing was done".into());
    }
    if let Err(problem) = local.stop() {
        return Err(go_back(&local, &problem));
    }
    say!("✓ stopped PostgreSQL here");
    if let Err(problem) = has_all(c, &local, other).await {
        return Err(go_back(&local, &problem));
    }
    say!("✓ the standby has everything");
    let asked = sqlx::query("SELECT pg_promote(true, 60)")
        .execute(&mut there)
        .await;
    let refused = asked.as_ref().err().and_then(|e| e.as_database_error());
    // Only after this answer it is certain that it has not started to promote.
    if let Some(refused) = refused.filter(|e| e.code().as_deref() == Some(NO_RIGHT)) {
        return Err(go_back(&local, &format!("the standby refused: {refused}")));
    }
    let Some(found) = until_primary(c, other).await else {
        return Err(format!(
            "it is not known whether {} became the primary, so PostgreSQL stays off here.\n  \
             Look at `iris database status`. If it is the primary: run `sudo iris database \
             rejoin` here. If it is still the standby: start PostgreSQL here",
            c.servers[other].address
        ));
    };
    say!("✓ {} is the primary", c.servers[other].address);
    let announced = c.announce(&found, false).await;
    become_standby(c, &local, other).await.map_err(|e| {
        format!("{e}\n  The new primary works. Run here: sudo iris database rejoin")
    })?;
    say!("✓ this server follows it");
    if c.three() {
        others_follow(c, other).await;
    }
    if !announced.is_ok_and(|sure| sure) {
        say!(
            "! Fewer than half of the Iris nodes know of the switch. Do not restart this server \
             before Iris works on the others"
        );
        return Ok(false);
    }
    say!("You can restart this server now");
    Ok(true)
}

/// The other standbys follow the new primary too.
async fn others_follow(c: &Context, primary: usize) {
    for i in c.others().unwrap_or_default() {
        let follows = async {
            let look = c.all.look(i).await?;
            if look.server.timeline.is_some() {
                return Err(format!("{} is no standby", c.servers[i].address));
            }
            c.all
                .follow(i, &look, primary, std::future::ready(Ok(())))
                .await
        };
        if i != primary {
            match follows.await {
                Ok(()) => say!("✓ {} follows it", c.servers[i].address),
                Err(e) => say!("! {e}\n  Run there: sudo iris database rejoin"),
            }
        }
    }
}

async fn become_standby(c: &Context, local: &Local, primary: usize) -> Result<(), String> {
    let mut there = c.login(primary).await?;
    let name = c.slot(c.here()?);
    let slot = format!(
        "SELECT pg_create_physical_replication_slot('{name}', true) WHERE NOT EXISTS \
         (SELECT FROM pg_replication_slots WHERE slot_name = '{name}')"
    );
    let made = sqlx::query(&slot).execute(&mut there).await;
    made.map_err(|e| format!("the slot for this server: {e}"))?;
    follow_at_start(c, local, &local.data, primary)?;
    local.start()?;
    // The slots for the other servers would keep all WAL here for ever.
    let names: Vec<String> = c
        .others()?
        .iter()
        .map(|i| format!("'{}'", c.slot(*i)))
        .collect();
    local.sql(&format!(
        "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots \
         WHERE slot_name IN ({}) AND NOT active",
        names.join(", ")
    ))?;
    if follows(local).await {
        return Ok(());
    }
    Err("this server does not follow the new primary".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn while_iris_switches_nobody_is_told_to_promote() {
        let switching = advice(Some("10.0.0.1:5432"), 2);
        assert!(switching.contains("10.0.0.1:5432") && switching.contains("wait"));
        assert!(advice(None, 2).contains("wait"));
        // Iris does not switch then, so waiting would be wrong.
        let alone = advice(None, 1);
        assert!(!alone.contains("wait") && alone.contains("auto off --force"));
    }
}
