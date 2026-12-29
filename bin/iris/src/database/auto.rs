//! `auto on` and `auto off`: whether Iris switches by itself (spec 033), and a planned switch
//! while it is on.

use std::time::Duration;

use iris_cluster::raft::Ask;
use iris_cluster::switch::{Change, REPAIR_SOCKET};
use iris_db::switch::Look;
use sqlx::ConnectOptions;

use super::context::{Context, View};

const OLDEST_VERSION: i32 = 150_000;
/// `pg_promote` takes a second or two.
const SETTLES_WITHIN: Duration = Duration::from_secs(10);
const SWITCHES_WITHIN: Duration = Duration::from_secs(90);

/// Whether each node with a database server can switch and repair.
fn nodes_ready(c: &Context, view: &View) -> Result<(), String> {
    for (name, answer) in &view.answers {
        let Some(answer) = answer else {
            return Err(format!("the Iris node {name} does not answer"));
        };
        if !answer.switches {
            return Err(format!("the Iris node {name} has an older version"));
        }
    }
    for (i, ip) in c.ips.iter().enumerate() {
        let address = &c.servers[i].address;
        let node = c.names.iter().find(|(_, node)| node == ip);
        let (node, _) = node.ok_or_else(|| format!("no Iris node runs on {address}"))?;
        let helper = if *node == c.node_id {
            std::path::Path::new(REPAIR_SOCKET).exists()
        } else {
            let answer = view.answers.iter().find(|(name, _)| name == node);
            answer.is_some_and(|(_, a)| a.as_ref().is_some_and(|a| a.helper))
        };
        if !helper {
            return Err(format!(
                "{address} cannot be repaired by Iris yet: run `sudo iris database {}` there",
                if view.primary() == Ok(i) {
                    "prepare"
                } else {
                    "standby"
                }
            ));
        }
    }
    Ok(())
}

/// Whether each server is ready.
fn servers_ready(c: &Context, looks: &[Look], primary: usize) -> Result<(), String> {
    for (i, look) in looks.iter().enumerate() {
        let address = &c.servers[i].address;
        if look.version < OLDEST_VERSION {
            return Err(format!("{address} has a PostgreSQL before 15"));
        }
        if !look.rewinds {
            return Err(format!("{address} does not use wal_log_hints: restart it"));
        }
        let name = &c.all.0[i].name;
        if i != primary && !(look.receives && looks[primary].sends_to.contains(name)) {
            return Err(format!(
                "{address} does not follow the primary: run `sudo iris database standby` there"
            ));
        }
    }
    Ok(())
}

/// Writes of Iris must wait for a standby.
async fn waits(c: &Context, primary: usize) -> Result<(), String> {
    let failed = |e: sqlx::Error| format!("{}: {e}", c.servers[primary].address);
    let mut conn = c.servers[primary].options.connect().await.map_err(failed)?;
    let set: String = sqlx::query_scalar("SHOW synchronous_commit")
        .fetch_one(&mut conn)
        .await
        .map_err(failed)?;
    if matches!(set.as_str(), "on" | "remote_apply") {
        return Ok(());
    }
    Err(format!("set synchronous_commit = on for Iris; it is {set}"))
}

async fn synchronous(c: &Context, on: bool) -> Vec<String> {
    let all = (0..c.servers.len()).map(|i| c.all.set_synchronous(i, on));
    let done = futures::future::join_all(all).await;
    done.into_iter().filter_map(Result::err).collect()
}

pub async fn on(c: &Context) -> Result<bool, String> {
    if !c.three() {
        return Err("this needs three database servers in data.database.hosts".into());
    }
    if c.decisions().await.is_some_and(|d| d.auto) {
        println!("Nothing to do: the automatic switch is on");
        return Ok(true);
    }
    let view = c.view().await?;
    let primary = view.primary()?;
    nodes_ready(c, &view)?;
    let looks = c.all.look_at_all().await;
    let looks = looks.into_iter().collect::<Result<Vec<Look>, _>>()?;
    servers_ready(c, &looks, primary)?;
    waits(c, primary).await?;
    if !c.agreed(&[
        "let each write wait until one of the two standbys has it, so that none can be lost".into(),
        "let Iris make a standby the primary when the primary is lost for 15 seconds".into(),
        "let Iris repair a server that comes back: its changes that no other server has go".into(),
    ])? {
        return Ok(true);
    }
    let mut problems = synchronous(c, true).await;
    if problems.is_empty() {
        problems.extend(c.all.mark(primary, true).await.err());
    }
    if problems.is_empty() {
        let on = c.cluster.ask_leader(&Ask::Add(Change::Auto(true))).await;
        problems.extend(on.err().map(|e| e.message));
    }
    if problems.is_empty() {
        println!("✓ the automatic switch is on");
        return Ok(true);
    }
    // It may be on all the same if only the answer was lost. After this nothing can come late.
    let sure = c.cluster.ask_leader(&Ask::Add(Change::Check)).await;
    if sure.is_ok_and(|d| !d.auto) {
        problems.extend(synchronous(c, false).await);
    }
    Err(problems.join("\n  "))
}

/// No write waits any more, and standbys that were cut off for a switch follow again.
async fn leave(c: &Context) -> Vec<String> {
    let primary = match c.view().await.and_then(|v| v.primary()) {
        Ok(primary) => primary,
        Err(problem) => return vec![problem],
    };
    let mut problems = vec![];
    for i in 0..c.servers.len() {
        let done = async {
            let look = c.all.look(i).await?;
            if look.server.timeline.is_some() && i != primary {
                // An outdated primary would tell its clients that waiting writes are safe.
                return Ok(());
            }
            c.all.set_synchronous(i, false).await?;
            if i != primary && look.conninfo.is_empty() {
                let yes = std::future::ready(Ok(()));
                c.all.follow(i, &look, primary, yes).await?;
            }
            Ok(())
        };
        problems.extend(done.await.err());
    }
    problems
}

pub async fn off(c: &Context) -> Result<bool, String> {
    if !c.three() {
        return Err("the automatic switch is only for three database servers".into());
    }
    let now = c.decisions().await;
    if now.as_ref().is_some_and(|d| d.entry == 0) {
        // Older nodes could not read an entry about it.
        println!("Nothing to do: the automatic switch was never on");
        return Ok(true);
    }
    let moving = now.is_some_and(|d| d.pending().is_some());
    if !c.agreed(&[
        "leave the primary where it is; when it is lost, use `iris database promote`".into(),
        "let no write wait for a standby any more".into(),
    ])? {
        return Ok(true);
    }
    let off = if c.options.force {
        Change::Off
    } else {
        Change::Auto(false)
    };
    let off = c.cluster.ask_leader(&Ask::Add(off)).await;
    off.map_err(|e| {
        format!(
            "{}\n  --force ends a switch that cannot be completed",
            e.message
        )
    })?;
    println!("✓ the automatic switch is off");
    if moving {
        // The leader may just have told a standby to become the primary.
        println!("… a switch was under way: waiting until nothing changes any more");
        tokio::time::sleep(SETTLES_WITHIN).await;
    }
    let problems = leave(c).await;
    for problem in &problems {
        println!("! {problem}");
    }
    if !problems.is_empty() {
        println!("  Run this again when all servers answer. Until then writes may wait there");
    }
    Ok(problems.is_empty())
}

/// The leader does the same as after a loss, only at once.
pub async fn switchover(c: &Context, number: u64) -> Result<bool, String> {
    let view = c.view().await?;
    let primary = view.primary()?;
    if !c.agreed(&[
        format!(
            "make one of the standbys the primary instead of {}: Iris waits for some seconds, \
             mail goes on",
            c.servers[primary].address
        ),
        "make the present primary a standby".into(),
    ])? {
        return Ok(true);
    }
    let asked = c.cluster.ask_leader(&Ask::Switch).await;
    asked.map_err(|e| e.message)?;
    println!("… the leader switches");
    let end = tokio::time::Instant::now() + SWITCHES_WITHIN;
    while tokio::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let now = c.decisions().await;
        if let Some(now) = now.filter(|d| d.number > number && d.pending().is_none()) {
            println!(
                "✓ {} is the primary. The earlier one follows it within a minute: see `iris \
                 database status`",
                now.server
            );
            return Ok(true);
        }
    }
    Err(
        "the switch is not complete: see `iris database status`, and the log of Iris on the \
         leader"
            .into(),
    )
}
