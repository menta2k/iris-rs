//! `prepare`, and what it and the copies write.

use std::net::IpAddr;
use std::time::Duration;

use super::context::Context;
use super::copy::Needs;
use super::files::{
    access, check_names, kept, listen, passfile, settings, Settings, MAX_KEPT_WAL, ROLE,
};
use super::postgres::{Local, PASSFILE};
use super::signals::say;
use super::units;

const OLDEST_VERSION: i64 = 130_000;
/// The first that lets a role change where a standby connects to.
const OLDEST_FOR_THREE: i64 = 150_000;
const HINTS: &str = "SELECT current_setting('wal_log_hints')::bool OR \
    current_setting('data_checksums')::bool";
const SETTINGS: &str = "conf.d/iris.conf";

fn login(c: &Context, server: usize) -> Result<(&str, &str), String> {
    let o = &c.servers[server].options;
    let user = o.get_username();
    let login = (user, o.get_database().unwrap_or(user));
    check_names(login)?;
    Ok(login)
}

/// Writes the settings, the password and the access. Gives the earlier `pg_hba.conf`.
/// `primary`: the server to follow. `needs`: of a new copy.
pub fn write_files(
    c: &Context,
    local: &Local,
    listen: Option<String>,
    primary: usize,
    needs: Option<&Needs>,
) -> Result<String, String> {
    let here = c.here()?;
    let hba = local.config("pg_hba.conf");
    let before = local.read(&hba)?;
    let text = access(&before, login(c, here)?, &c.ips, &c.nodes)?;
    let password = local.config(PASSFILE);
    let file = local.config(SETTINGS);
    let present = local.read(&file).unwrap_or_default();
    local.write(&password, &passfile(&c.password))?;
    let new = settings(&Settings {
        other: (!c.three()).then(|| (c.ips[primary], c.servers[primary].options.get_port())),
        slot: c.slot(here),
        version: local.version.parse::<i32>().unwrap_or(0) * 10_000,
        passfile: &password,
        listen,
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
pub fn listening(local: &Local, ip: IpAddr) -> (Option<String>, bool) {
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

/// What three servers need more: the rights of the role to switch and to repair.
fn rights(c: &Context, local: &Local, here: usize) -> Result<(), String> {
    let (user, database) = login(c, here)?;
    let files = "pg_ls_dir(text, boolean, boolean), pg_stat_file(text, boolean), \
                 pg_read_binary_file(text), pg_read_binary_file(text, bigint, bigint, boolean)";
    let grants = format!(
        "GRANT pg_monitor TO {ROLE};\n\
         GRANT ALTER SYSTEM ON PARAMETER primary_conninfo, synchronous_standby_names TO {ROLE};\n\
         GRANT EXECUTE ON FUNCTION pg_promote(boolean, integer), pg_reload_conf(), {files} \
         TO {ROLE};\n"
    );
    local.sql(&grants)?;
    // Rights on functions are per database. The table is not of the login of Iris, which could
    // add a trigger that runs with the rights of the role.
    local.sql_in(
        database,
        &format!(
            "DO $$ BEGIN IF EXISTS (SELECT FROM pg_namespace WHERE nspname = 'iris_switch' AND \
             nspowner <> current_user::regrole) THEN RAISE EXCEPTION \
             'the schema iris_switch belongs to somebody else'; END IF; END $$;\n\
             CREATE SCHEMA IF NOT EXISTS iris_switch;\n\
             CREATE TABLE IF NOT EXISTS iris_switch.primary_server (\
             one boolean PRIMARY KEY DEFAULT true CHECK (one), timeline integer NOT NULL);\n\
             INSERT INTO iris_switch.primary_server (timeline) VALUES (0) ON CONFLICT DO NOTHING;\n\
             GRANT EXECUTE ON FUNCTION pg_promote(boolean, integer), pg_reload_conf() TO {ROLE};\n\
             GRANT USAGE ON SCHEMA iris_switch TO {ROLE}, \"{user}\";\n\
             GRANT SELECT ON iris_switch.primary_server TO {ROLE}, \"{user}\";\n\
             GRANT UPDATE ON iris_switch.primary_server TO {ROLE};"
        ),
    )?;
    Ok(())
}

pub async fn prepare(c: &Context) -> Result<bool, String> {
    let here = c.here()?;
    let other = c.others()?[0];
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
    if c.three() && version.parse::<i64>().unwrap_or(0) < OLDEST_FOR_THREE {
        return Err("three servers need PostgreSQL 15 or later".into());
    }
    if local.sql("SHOW wal_level")? == "minimal" {
        return Err("set wal_level = replica in postgresql.conf and restart PostgreSQL".into());
    }
    let (listen, reached) = listening(&local, c.ips[here]);
    let hints = !c.three() || local.sql(HINTS)? == "t";
    let list = |ips: &[IpAddr]| {
        let all: Vec<_> = ips.iter().map(ToString::to_string).collect();
        all.join(", ")
    };
    let mut plan = vec![
        if c.three() {
            format!("make the role {ROLE}, which may read all data, and switch the servers")
        } else {
            format!("make the role {ROLE}, which may only replicate and promote")
        },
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
    if !hints {
        plan.push(if c.options.restart {
            "set wal_log_hints, which a repair needs, and restart PostgreSQL".into()
        } else {
            "set wal_log_hints, which a repair needs: after the next restart".into()
        });
    }
    if c.three() {
        plan.push("let Iris repair the database server on this node".into());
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
    if c.three() {
        rights(c, &local, here)?;
    }
    println!("✓ made the role {ROLE}");
    let before = write_files(c, &local, listen, other, None)?;
    let wrong = "SELECT coalesce(string_agg(error, '; '), '') FROM pg_hba_file_rules \
                 WHERE error IS NOT NULL";
    let wrong = local.sql(wrong)?;
    if !wrong.is_empty() {
        local.write(&local.config("pg_hba.conf"), &before)?;
        return Err(format!(
            "pg_hba.conf has a mistake, so it was left as it was: {wrong}"
        ));
    }
    let restart = !reached || !hints;
    if restart && c.options.restart {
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
    if c.three() {
        units::install(&c.options)?;
    }
    if restart && !c.options.restart {
        println!(
            "! PostgreSQL does not use all new settings yet. Restart it, or run this again with \
             --restart"
        );
        return Ok(false);
    }
    c.login(here).await?;
    let others: Vec<&str> = c
        .others()?
        .iter()
        .map(|i| c.servers[*i].address.as_str())
        .collect();
    println!(
        "✓ the standbys can connect\n\nNow, on {}: sudo iris database standby",
        others.join(" and then on ")
    );
    Ok(true)
}
