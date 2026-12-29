//! PostgreSQL on this server, as the packages of Debian and Ubuntu set it up. Its files are
//! changed as the user `postgres`, who could replace them by links, never as root.

use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use super::files::control;
use crate::host::{systemctl, unit_property};

const RUNUSER: &str = "/usr/sbin/runuser";
const LIST: &str = "/usr/bin/pg_lsclusters";
const START: &str = "start.conf";
const PSQL: &str = "/usr/bin/psql";
pub use iris_db::switch::PASSFILE;

/// So that the password is in no log of the server.
const QUIET: &str = "SET log_statement = 'none'; SET log_min_duration_statement = -1; \
    SET log_min_error_statement = 'panic'; SET password_encryption = 'scram-sha-256';\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    pub version: String,
    name: String,
    port: u16,
    pub data: String,
}

/// Without the environment of this command, which holds the secrets of Iris.
fn as_postgres(program: &str) -> Command {
    let mut command = Command::new(RUNUSER);
    command
        .args(["-u", "postgres", "--", program])
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C")
        .current_dir("/");
    command
}

/// Runs a program as `postgres`, with `input`. Its output, or its message.
fn run(program: &str, args: &[&str], input: &str) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("{program} could not be started: {e}");
    let mut child = as_postgres(program)
        .args(args)
        // Ctrl-C must not end a step in the middle.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(mut stdin) = child.stdin.take() {
        // A program that ends early says why.
        let _ = stdin.write_all(input.as_bytes());
    }
    let done = child.wait_with_output().map_err(failed)?;
    if done.status.success() {
        return Ok(String::from_utf8_lossy(&done.stdout).trim_end().to_string());
    }
    Err(String::from_utf8_lossy(&done.stderr).trim().to_string())
}

fn parse(list: &str) -> Vec<Local> {
    let of = |line: &str| {
        let f: Vec<&str> = line.split_whitespace().collect();
        Some(Local {
            version: (*f.first()?).into(),
            name: (*f.get(1)?).into(),
            port: f.get(2)?.parse().ok()?,
            data: (*f.get(5)?).into(),
        })
    };
    list.lines().filter_map(of).collect()
}

impl Local {
    /// The one with the port of this server in `data.database.hosts`.
    pub fn find(port: u16) -> Result<Self, String> {
        if !std::path::Path::new(LIST).exists() {
            return Err(format!(
                "{LIST} is missing: these commands need the PostgreSQL packages of Debian or \
                 Ubuntu"
            ));
        }
        let all = parse(&run(LIST, &["--no-header"], "")?);
        all.into_iter().find(|c| c.port == port).ok_or_else(|| {
            format!(
                "there is no PostgreSQL with the port {port} here. Install the same version as \
                 on the primary; `pg_lsclusters` shows what is there"
            )
        })
    }

    pub fn config(&self, file: &str) -> String {
        format!("/etc/postgresql/{}/{}/{file}", self.version, self.name)
    }

    fn program(&self, name: &str) -> String {
        format!("/usr/lib/postgresql/{}/bin/{name}", self.version)
    }

    pub fn has_library(&self, file: &str) -> bool {
        let path = format!("/usr/lib/postgresql/{}/lib/{file}", self.version);
        std::path::Path::new(&path).exists()
    }

    /// Whether somebody has stopped it. `false` if it runs, or ended by itself.
    pub fn was_stopped(&self) -> bool {
        if run("/usr/bin/test", &["-e", &self.stopped()], "").is_ok() {
            return false;
        }
        !matches!(
            unit_property(&self.unit(), "ActiveState").as_str(),
            "active" | "failed"
        )
    }

    fn unit(&self) -> String {
        format!("postgresql@{}-{}.service", self.version, self.name)
    }

    pub fn start(&self) -> Result<(), String> {
        systemctl(&["start", &self.unit()])?;
        self.remove(&self.stopped())
    }

    pub fn stop(&self) -> Result<(), String> {
        self.write(&self.stopped(), "")?;
        systemctl(&["stop", &self.unit()])
    }

    /// There while a command of Iris has stopped PostgreSQL, so that the next one can go on if
    /// this one is killed.
    fn stopped(&self) -> String {
        format!("{}.iris-stopped", self.data)
    }

    /// Goes on where an earlier command was killed between two folders: the new copy was
    /// complete then.
    pub fn end_swap(&self, new: &str) -> Result<(), String> {
        let there = |path: &str| run("/usr/bin/test", &["-e", path], "").is_ok();
        if there(&self.data) || !there(new) {
            return Ok(());
        }
        self.rename(new, &self.data)?;
        self.unmix()
    }

    pub fn restart(&self) -> Result<(), String> {
        systemctl(&["restart", &self.unit()])
    }

    /// As the administrator of the database.
    pub fn sql(&self, text: &str) -> Result<String, String> {
        let port = self.port.to_string();
        let args = [
            "-X",
            "-A",
            "-t",
            "-q",
            "-w",
            "-v",
            "ON_ERROR_STOP=1",
            "-p",
            &port,
            "-d",
            "postgres",
            "-f",
            "-",
        ];
        run(PSQL, &args, &format!("{QUIET}{text}"))
    }

    /// As the administrator, in another database than `postgres`.
    pub fn sql_in(&self, database: &str, text: &str) -> Result<String, String> {
        self.sql(&format!("\\connect \"{database}\"\n{QUIET}{text}"))
    }

    pub fn answers(&self) -> bool {
        self.sql("SELECT 1").is_ok()
    }

    /// What the files say, also if it does not run.
    pub fn control(&self, field: &str) -> Result<String, String> {
        let text = run(&self.program("pg_controldata"), &["-D", &self.data], "")?;
        control(&text, field).ok_or_else(|| format!("pg_controldata does not say \"{field}\""))
    }

    pub fn read(&self, path: &str) -> Result<String, String> {
        run("/usr/bin/cat", &["--", path], "").map(|t| t + "\n")
    }

    /// Replaces the file in one step. Only `postgres` can read it.
    pub fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let script = "umask 077 && mkdir -p \"$(dirname \"$1\")\" && cat > \"$1.new\" && \
                      sync \"$1.new\" && mv -f \"$1.new\" \"$1\" && sync \"$(dirname \"$1\")\"";
        run("/bin/sh", &["-c", script, "sh", path], text).map(drop)
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        run("/usr/bin/mv", &["-T", "--", from, to], "").map(drop)
    }

    /// Only for folders that a command of Iris has made or moved.
    pub fn remove(&self, folder: &str) -> Result<(), String> {
        run("/usr/bin/rm", &["-rf", "--", folder], "").map(drop)
    }

    /// Makes the data in `folder` a standby at the next start.
    pub fn mark_as_standby(&self, folder: &str) -> Result<(), String> {
        self.write(&format!("{folder}/standby.signal"), "")
    }

    /// The settings in `folder` that were changed with SQL.
    pub fn auto_conf(&self, folder: &str) -> Result<String, String> {
        self.read(&format!("{folder}/postgresql.auto.conf"))
    }

    pub fn write_auto_conf(&self, folder: &str, text: &str) -> Result<(), String> {
        self.write(&format!("{folder}/postgresql.auto.conf"), text)
    }

    /// Beside the data, which `pg_rewind` changes. While it is there, the data may be a mix of
    /// two servers, and can only be replaced.
    pub fn mixed(&self) -> String {
        format!("{}.iris-mixed", self.data)
    }

    pub fn is_mixed(&self) -> bool {
        run("/usr/bin/test", &["-e", &self.mixed()], "").is_ok()
    }

    /// Fetches what differs from the server `from` (address, port).
    pub fn rewind(&self, from: (&str, u16)) -> Result<(), String> {
        let source = format!(
            "host={} port={} user={} dbname=postgres connect_timeout=5",
            from.0,
            from.1,
            super::files::ROLE
        );
        // Not even after a restart of the machine may such data start.
        let start = self.config(START);
        let before = self.read(&start).unwrap_or_else(|_| "auto\n".into());
        self.write(&self.mixed(), &before)?;
        self.write(&start, "disabled\n")?;
        let config = self.config("postgresql.conf");
        let done = as_postgres(&self.program("pg_rewind"))
            .args(["-D", &self.data, "--config-file", &config])
            .args(["--source-server", &source])
            .env("PGPASSFILE", self.config(PASSFILE))
            // Since version 16: no server gets the password itself.
            .env("PGREQUIREAUTH", "scram-sha-256")
            .stdin(Stdio::null())
            .process_group(0)
            .status()
            .map_err(|e| format!("pg_rewind could not be started: {e}"))?;
        if done.success() {
            return self.unmix();
        }
        Err("the differences could not be fetched: see the message above".into())
    }

    /// The data is complete, and may start again.
    pub fn unmix(&self) -> Result<(), String> {
        if self.is_mixed() {
            self.write(&self.config(START), &self.read(&self.mixed())?)?;
        }
        self.remove(&self.mixed())
    }

    /// Whether the data can be moved to another folder and removed later.
    pub fn check_folder(&self) -> Result<(), String> {
        let data = std::path::Path::new(&self.data);
        let about = |p: &std::path::Path| {
            let about = std::fs::symlink_metadata(p);
            about.map_err(|e| format!("{}: {e}", p.display()))
        };
        let own = about(data)?;
        let parent = about(data.parent().unwrap_or(data))?;
        let wal = data.join("pg_wal");
        if own.is_symlink() || own.dev() != parent.dev() || about(&wal)?.is_symlink() {
            return Err(format!(
                "{} or its pg_wal is a link or a disk of its own, which this command cannot \
                 replace. Move PostgreSQL to an ordinary folder first",
                self.data
            ));
        }
        Ok(())
    }

    /// Copies the server `from` (address, port), and makes the slot there.
    pub fn copy(&self, from: (&str, u16), slot: &str, to: &str) -> Result<(), String> {
        let port = from.1.to_string();
        let done = as_postgres(&self.program("pg_basebackup"))
            .args(["-h", from.0, "-p", &port, "-U", super::files::ROLE, "-w"])
            .args(["-D", to, "-X", "stream", "-c", "fast"])
            .args(["-C", "-S", slot])
            .env("PGPASSFILE", self.config(PASSFILE))
            // Since version 16: no server gets the password itself.
            .env("PGREQUIREAUTH", "scram-sha-256")
            .stdin(Stdio::null())
            .status()
            .map_err(|e| format!("pg_basebackup could not be started: {e}"))?;
        if done.success() {
            return Ok(());
        }
        Err("the copy failed: see the message above".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters() {
        let list =
            "16  main 5432 online,recovery postgres /var/lib/postgresql/16/main /var/log/x.log\n\
                    17  b    5433 down   <unknown> /srv/b /var/log/y.log\n\nbroken\n";
        let all = parse(list);
        assert_eq!(all.len(), 2);
        assert_eq!(
            (all[0].port, all[0].data.as_str()),
            (5432, "/var/lib/postgresql/16/main")
        );
        assert_eq!(
            all[1].config("pg_hba.conf"),
            "/etc/postgresql/17/b/pg_hba.conf"
        );
        assert_eq!(all[1].unit(), "postgresql@17-b.service");
    }

    #[test]
    fn no_secret_reaches_a_program_of_postgres() {
        let command = as_postgres("/usr/bin/env");
        let names: Vec<_> = command.get_envs().map(|(name, _)| name).collect();
        assert_eq!(names, ["LC_ALL", "PATH"]);
        // `env_clear` is not visible in `get_envs`, but in the way it is shown.
        assert!(format!("{command:?}").contains("env -i "), "{command:?}");
    }
}
