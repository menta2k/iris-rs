//! `iris kumomta`: connects KumoMTA on a node with Iris (spec 022). KumoMTA is installed with
//! a policy of its own, Iris may not write there, and may not restart it.

mod args;
mod files;
mod plan;

use std::path::Path;
use std::time::Duration;

use iris_config::Config;
use iris_core::node_services::{MtaState, PolicyUse, RestartWay};
use iris_mta::inspect::{DEFAULT_POLICY, KUMOD};
use iris_mta::MtaAdapter;

use crate::host::{systemctl, unit_property, Host, Machine};
use crate::service_config;
use args::{Action, Options, USAGE};
use files::{id_of, Folder};
use plan::{
    is_ours, plan, Installed, Plan, BEFORE, ETC, GENERATED, SECRETS, SHIPPED, SOCKET, SOCKET_PATH,
    SOCKET_UNIT, UNCONNECTED, UNITS,
};

const KUMOMTA: &str = "kumomta.service";
const IRIS: &str = "iris.service";
/// There until both services have been restarted. A reboot restarts them too.
const PENDING: &str = "/run/iris-kumomta-install.pending";
const STARTS_WITHIN: Duration = Duration::from_secs(30);

/// Runs `iris kumomta …` and gives the exit code. `None` if it is another command.
pub async fn command() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("kumomta") {
        let verbs = ["install", "status", "uninstall"];
        let misplaced = |w: &[String]| w[0] == "kumomta" && verbs.contains(&w[1].as_str());
        if args.windows(2).any(misplaced) {
            // Otherwise Iris itself would start.
            eprintln!("`kumomta` must come first: iris kumomta install --config FILE");
            return Some(2);
        }
        return None;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Some(0);
    }
    let options = match args::parse(&args[1..]) {
        Ok(options) => options,
        Err(problem) => {
            eprintln!("{problem}\n\n{USAGE}");
            return Some(2);
        }
    };
    let host = Machine;
    if options.action != Action::Status && !options.dry_run && !host.is_root() {
        eprintln!("this needs root: use sudo");
        return Some(1);
    }
    let done = match options.action {
        Action::Install => install(&host, &options).await,
        Action::Status => status(&host, &options).await,
        Action::Uninstall => uninstall(&host, &options),
    };
    Some(match done {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(problem) => {
            eprintln!("✗ {problem}");
            1
        }
    })
}

/// Iris as its service will be, not as it is now.
fn connected(mut cfg: Config) -> Config {
    cfg.kumomta.stub = false;
    if cfg.kumomta.config_path == UNCONNECTED {
        cfg.kumomta.config_path = GENERATED.into();
    }
    cfg
}

fn policy_folder(folder: &str) -> Result<Folder, String> {
    let uid = id_of("/etc/passwd", "kumod")?;
    let gid = id_of("/etc/group", "kumod")?;
    let etc = Folder::open(Path::new(ETC))?;
    // KumoMTA must be able to read the keys that Iris writes there.
    for name in ["dkim", "tls", SECRETS] {
        etc.shared(name, uid, gid, 0o2770)?;
    }
    etc.shared(folder, uid, gid, 0o2775)
}

fn write_unit(path: &str, text: &str) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{path} cannot be written: {e}");
    if let Some(folder) = Path::new(path).parent() {
        std::fs::create_dir_all(folder).map_err(failed)?;
    }
    let new = format!("{path}.new");
    std::fs::write(&new, text).map_err(failed)?;
    std::fs::rename(&new, path).map_err(failed)?;
    println!("✓ wrote {path}");
    Ok(())
}

fn apply(plan: &Plan) -> Result<(), String> {
    id_of("/etc/group", "iris")?;
    policy_folder(&plan.folder)?;
    println!("✓ Iris may write the policy, and KumoMTA may read its keys and passwords");
    if let Some(loader) = &plan.loader {
        // Always the standard place, also if the generated policy is in another folder.
        let folder = policy_folder("policy")?;
        if loader.keep {
            folder.rename("init.lua", "init.lua.before-iris")?;
            println!("✓ kept the present policy as {BEFORE}");
        }
        folder.write("init.lua", &loader.text)?;
        println!("✓ {DEFAULT_POLICY} loads the policy of Iris");
    }
    for (path, text) in &plan.units {
        write_unit(path, text)?;
    }
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--quiet", SOCKET_UNIT])?;
    // Not `--now`: a changed socket must be opened again.
    systemctl(&["restart", SOCKET_UNIT])?;
    println!("✓ Iris may restart KumoMTA, and nothing else");
    Ok(())
}

async fn wait_for(mta: &dyn MtaAdapter) -> MtaState {
    let end = tokio::time::Instant::now() + STARTS_WITHIN;
    loop {
        let state = mta.state().await;
        if (state.running && state.problem.is_none()) || tokio::time::Instant::now() > end {
            return state;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

async fn install(host: &dyn Host, options: &Options) -> Result<bool, String> {
    if !host.exists(KUMOD) {
        return Err(format!(
            "{KUMOD} is missing: install the package `kumomta` first (https://docs.kumomta.com)"
        ));
    }
    let cfg = connected(service_config::load(
        host,
        &options.config,
        &options.env_file,
    )?);
    let k = &cfg.kumomta;
    let plan = plan(
        host,
        options,
        &Installed {
            kumomta_start: unit_property(KUMOMTA, "ExecStart"),
            config_path: k.config_path.clone(),
            smtp_auth_env: k.smtp_auth_env_path.clone(),
            webhook_env: k.webhook_secret_env_path.clone(),
        },
    )?;
    let changes = plan.loader.is_some() || !plan.units.is_empty();
    if options.dry_run {
        if let Some(loader) = &plan.loader {
            if loader.keep {
                println!("Would keep {DEFAULT_POLICY} as {BEFORE}");
            }
            println!("Would write {DEFAULT_POLICY}:\n\n{}", loader.text);
        }
        for (path, text) in &plan.units {
            println!("Would write {path}:\n\n{text}");
        }
        println!(
            "{}",
            if changes {
                "Would restart KumoMTA and Iris"
            } else {
                "Nothing to do, except to check the rights of the folders"
            }
        );
        return Ok(true);
    }
    if changes {
        std::fs::write(PENDING, "").map_err(|e| format!("{PENDING}: {e}"))?;
    }
    apply(&plan)?;
    let mta = crate::mta::live(&cfg);
    if host.exists(PENDING) || !host.is_active(KUMOMTA) {
        println!("… restarting KumoMTA, which may take a while if it sends mail");
        systemctl(&["reset-failed", KUMOMTA]).ok();
        systemctl(&["restart", KUMOMTA])?;
        // Not started if the administrator has it off.
        systemctl(&["try-restart", IRIS])?;
        let _ = std::fs::remove_file(PENDING);
    }
    if plan.foreign {
        println!(
            "! you have connected KumoMTA yourself, so it gets passwords for SMTP AUTH and \
             webhooks only if you hand them over: see docs/kumomta-config.md"
        );
    }
    let state = wait_for(&mta).await;
    let good = tell(host, &state);
    if !good {
        println!("\nTo go back: sudo iris kumomta uninstall");
    } else if !state.config_present {
        println!("\nNow apply the configuration in Iris. Until then KumoMTA works as before");
    }
    Ok(good)
}

/// Prints what works; whether all does.
fn tell(host: &dyn Host, s: &MtaState) -> bool {
    let mut good = true;
    let mut tell = |ok: bool, text: String| {
        good &= ok;
        println!("{} {text}", if ok { "✓" } else { "✗" });
    };
    match &s.problem {
        None => tell(true, "KumoMTA runs and answers".into()),
        Some(_) if !s.installed => tell(false, "KumoMTA is not installed".into()),
        Some(_) if !s.running => tell(
            false,
            "KumoMTA does not run: see `journalctl -u kumomta`".into(),
        ),
        Some(problem) => tell(false, format!("KumoMTA does not answer: {problem}")),
    }
    if let Some(loads) = &s.loads {
        match s.policy {
            PolicyUse::Iris => tell(true, format!("it loads {}", s.config_path)),
            PolicyUse::Other => tell(
                false,
                format!("it runs {loads}, which does not load {}", s.config_path),
            ),
            PolicyUse::Unknown => tell(false, format!("{loads} cannot be read")),
        }
    }
    let socket = host.is_active(SOCKET_UNIT);
    match s.restart {
        _ if socket => tell(true, "Iris may restart it".into()),
        RestartWay::Ready => tell(true, "Iris restarts it in the way that you have set".into()),
        _ => tell(
            false,
            "Iris may not restart it: run `sudo iris kumomta install`".into(),
        ),
    }
    good
}

async fn status(host: &dyn Host, options: &Options) -> Result<bool, String> {
    let cfg = service_config::load(host, &options.config, &options.env_file)?;
    // What `install` has set for the service.
    let ours = host.read(plan::IRIS_PATH)?.is_some_and(|t| is_ours(&t));
    let stub = cfg.kumomta.stub && !ours;
    let cfg = if ours { connected(cfg) } else { cfg };
    let state = crate::mta::live(&cfg).state().await;
    let good = tell(host, &state);
    if stub {
        println!("✗ Iris is in stub mode (IRIS_KUMOMTA_STUB)");
    }
    Ok(good && !stub)
}

fn uninstall(host: &dyn Host, options: &Options) -> Result<bool, String> {
    let mut present = vec![];
    for path in UNITS {
        match host.read(path)? {
            Some(text) if is_ours(&text) => present.push(path),
            _ => {}
        }
    }
    let loader = host.read(DEFAULT_POLICY)?.is_some_and(|t| is_ours(&t));
    if present.is_empty() && !loader {
        println!("Nothing to do: `iris kumomta install` was not run here");
        return Ok(true);
    }
    if options.dry_run {
        for path in present {
            println!("Would remove {path}");
        }
        if loader {
            println!("Would restore the earlier {DEFAULT_POLICY}");
        }
        println!("Would restart KumoMTA and Iris");
        return Ok(true);
    }
    if loader {
        let folder = policy_folder("policy")?;
        if folder.has("init.lua.before-iris") {
            folder.rename("init.lua.before-iris", "init.lua")?;
        } else {
            let shipped = host.read(SHIPPED)?;
            folder.write("init.lua", &shipped.ok_or(format!("{SHIPPED} is missing"))?)?;
        }
        println!("✓ restored the earlier {DEFAULT_POLICY}");
    }
    if present.contains(&SOCKET_PATH) {
        systemctl(&["disable", "--now", "--quiet", SOCKET_UNIT])?;
    }
    // Otherwise Iris would take it for a way to restart.
    let _ = std::fs::remove_file(SOCKET);
    for path in present {
        std::fs::remove_file(path).map_err(|e| format!("{path}: {e}"))?;
        println!("✓ removed {path}");
    }
    systemctl(&["daemon-reload"])?;
    systemctl(&["reset-failed", KUMOMTA]).ok();
    systemctl(&["restart", KUMOMTA])?;
    systemctl(&["try-restart", IRIS])?;
    println!("✓ KumoMTA works without Iris again");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_of_the_proxmox_installer_is_replaced_and_others_stay() {
        let with = |path: &str| {
            let mut cfg = Config::default();
            cfg.kumomta.config_path = path.into();
            connected(cfg).kumomta
        };
        let k = with(UNCONNECTED);
        assert_eq!((k.config_path.as_str(), k.stub), (GENERATED, false));
        assert_eq!(with("/srv/x.lua").config_path, "/srv/x.lua");
    }
}
