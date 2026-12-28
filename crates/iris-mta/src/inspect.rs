//! Looks for KumoMTA on this host (spec 022).

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, SystemTime};

use iris_core::node_services::{PolicyUse, RestartWay};
use rustix::fs::{accessat, Access, AtFlags, CWD};
use rustix::time::{clock_gettime, ClockId};

pub const KUMOD: &str = "/opt/kumomta/sbin/kumod";
/// What KumoMTA loads if it is not told otherwise.
pub const DEFAULT_POLICY: &str = "/opt/kumomta/etc/policy/init.lua";

/// The running `kumod`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub args: Vec<String>,
    pub started: Option<SystemTime>,
}

const PASSWD: &str = "/etc/passwd";
const KUMOMTA_USER: &str = "kumod";
/// Policies are far smaller.
const MAX_POLICY_BYTES: u64 = 4 << 20;

/// The users that KumoMTA may run as. Others could give any program its name.
#[must_use]
pub fn owners() -> Vec<u32> {
    let passwd = std::fs::read_to_string(PASSWD).unwrap_or_default();
    let line = |l: &str| {
        l.strip_prefix(KUMOMTA_USER)?
            .strip_prefix(':')?
            .split(':')
            .nth(1)?
            .parse()
            .ok()
    };
    let kumod = passwd.lines().find_map(line);
    std::iter::once(0).chain(kumod).collect()
}

/// `proc` is `/proc`, except in tests.
#[must_use]
pub fn running(proc: &Path, owners: &[u32]) -> Option<Process> {
    let entries = std::fs::read_dir(proc).ok()?;
    let process = |dir: &Path| -> Option<Process> {
        let line = std::fs::read(dir.join("cmdline")).ok()?;
        let line = String::from_utf8_lossy(&line);
        let args: Vec<String> = line.split_terminator('\0').map(Into::into).collect();
        let program = Path::new(args.first()?).file_name()?;
        (program == "kumod").then(|| Process {
            started: started(dir),
            args,
        })
    };
    entries
        .flatten()
        .filter(|e| e.metadata().is_ok_and(|m| owners.contains(&m.uid())))
        .filter(|e| e.file_name().to_string_lossy().parse::<u32>().is_ok())
        .find_map(|e| process(&e.path()))
}

/// By the clock of the kernel. `/proc/uptime` and `btime` can be those of a container, and
/// the latter knows only whole seconds.
fn started(process: &Path) -> Option<SystemTime> {
    let stat = std::fs::read_to_string(process.join("stat")).ok()?;
    // The name of the program, in brackets, may contain spaces. Field 22 is the start.
    let fields = stat.rsplit_once(')')?.1;
    let ticks: u64 = fields.split_whitespace().nth(19)?.parse().ok()?;
    let start = Duration::from_millis(ticks * 1000 / rustix::param::clock_ticks_per_second());
    let now = Duration::try_from(clock_gettime(ClockId::Boottime)).ok()?;
    SystemTime::now().checked_sub(now.checked_sub(start)?)
}

/// Whether one of the files was changed after the start. KumoMTA gets passwords as variables,
/// which it reads only when it starts.
#[must_use]
pub fn outdated(started: SystemTime, files: &[String]) -> bool {
    let changed = |f: &String| std::fs::metadata(f).and_then(|m| m.modified()).ok();
    let files = files.iter().filter(|f| !f.is_empty());
    files.filter_map(changed).any(|t| t > started)
}

/// The value of `--policy`.
#[must_use]
pub fn policy_of(args: &[String]) -> String {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(path) = arg.strip_prefix("--policy=") {
            return path.into();
        }
        if arg == "--policy" {
            return args.next().cloned().unwrap_or_default();
        }
    }
    DEFAULT_POLICY.into()
}

/// Whether KumoMTA gets the generated policy if it is started with `loads`: it is that file,
/// or it mentions it.
#[must_use]
pub fn uses(loads: &str, generated: &str) -> PolicyUse {
    let same = |a: &str, b: &str| match (Path::new(a).canonicalize(), Path::new(b).canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    if same(loads, generated) {
        return PolicyUse::Iris;
    }
    let plain = |m: std::fs::Metadata| m.is_file() && m.len() <= MAX_POLICY_BYTES;
    if !std::fs::metadata(loads).is_ok_and(plain) {
        return PolicyUse::Unknown;
    }
    match std::fs::read_to_string(loads) {
        Ok(text) if mentions(&text, generated) => PolicyUse::Iris,
        Ok(_) => PolicyUse::Other,
        Err(_) => PolicyUse::Unknown,
    }
}

/// Whether the policy `text` loads the generated one.
#[must_use]
pub fn mentions(text: &str, generated: &str) -> bool {
    let name = Path::new(generated).file_stem().and_then(|n| n.to_str());
    let mut code = text.lines().map(str::trim).filter(|l| !l.starts_with("--"));
    name.is_some_and(|name| code.any(|l| l.contains(name)))
}

/// Why this process cannot replace the file. Nothing is written, because KumoMTA watches
/// the folder.
#[must_use]
pub fn write_problem(file: &str) -> Option<String> {
    let folder = Path::new(file).parent()?;
    // A missing folder is created.
    let there = folder.ancestors().find(|p| p.exists())?;
    let wanted = Access::WRITE_OK | Access::EXEC_OK;
    let e = accessat(CWD, there, wanted, AtFlags::EACCESS).err()?;
    let reason = std::io::Error::from(e);
    Some(format!("{}: {reason}", there.display()))
}

/// Whether the hook can work. `root`: this process has all rights.
#[must_use]
pub fn restart_way(url: &str, command: &str, socket: bool, root: bool) -> RestartWay {
    let command = command.trim();
    if !url.trim().is_empty() || socket {
        RestartWay::Ready
    } else if command.is_empty() {
        RestartWay::Missing
    } else if command.contains("systemctl") && !root {
        RestartWay::NeedsRights
    } else {
        RestartWay::Ready
    }
}
