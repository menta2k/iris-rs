//! `iris proxy`: sets up kumo-proxy on a node, so that the other nodes can send from its
//! addresses (spec 021 US2). KumoMTA ships the program, but no service for it.

mod args;
mod cluster;
mod host;
mod plan;

use std::net::SocketAddr;
use std::time::Duration;

use iris_core::proxy_route::RouteState;
use iris_selftest::proxy::answers;

use args::{Action, Options, USAGE};
use cluster::Cluster;
use host::{systemctl, Host, Machine};
use plan::{is_ours, listen_of, plan, Plan, MANUAL_UNIT, UNIT, UNIT_PATH};

const STARTS_WITHIN: Duration = Duration::from_secs(10);

/// Runs `iris proxy …` and gives the exit code. `None` if it is another command.
pub async fn command() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("proxy") {
        let verbs = ["install", "status", "uninstall"];
        let misplaced = |w: &[String]| w[0] == "proxy" && verbs.contains(&w[1].as_str());
        if args.windows(2).any(misplaced) {
            // Otherwise Iris itself would start.
            eprintln!("`proxy` must come first: iris proxy install --config FILE");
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
    let changes = options.action != Action::Status && !options.dry_run;
    if changes && !host.is_root() {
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

/// If this ends halfway, the service is off, so that the next run starts it.
async fn start(host: &dyn Host, plan: &Plan) -> Result<(), String> {
    if plan.write {
        let new = format!("{UNIT_PATH}.new");
        std::fs::write(&new, &plan.unit).map_err(|e| format!("{new} cannot be written: {e}"))?;
        if host.is_active(UNIT) {
            systemctl(&["stop", UNIT])?;
        }
        std::fs::rename(&new, UNIT_PATH)
            .map_err(|e| format!("{UNIT_PATH} cannot be written: {e}"))?;
        println!("✓ wrote {UNIT_PATH}");
    }
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--quiet", UNIT])?;
    if plan.restart || answers(&plan.listen.to_string()).await.state != RouteState::Works {
        systemctl(&["restart", UNIT])?;
        println!("✓ started {UNIT}, also after a reboot");
    } else {
        println!("✓ {UNIT} is running already");
    }
    Ok(())
}

async fn wait_for(listen: SocketAddr) -> Result<(), String> {
    let end = tokio::time::Instant::now() + STARTS_WITHIN;
    loop {
        let answer = answers(&listen.to_string()).await;
        if answer.state == RouteState::Works {
            println!("✓ the proxy answers on {listen}");
            return Ok(());
        }
        if tokio::time::Instant::now() > end {
            return Err(format!("{}. See `journalctl -u {UNIT}`", answer.detail));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

async fn install(host: &dyn Host, options: &Options) -> Result<bool, String> {
    let cluster = if options.no_register {
        None
    } else {
        Some(Cluster::load(host, options).await?)
    };
    let registered = cluster.as_ref().and_then(|c| c.endpoint.as_deref());
    let plan = plan(host, options, registered)?;
    let endpoint = plan.listen.to_string();
    let register = cluster
        .as_ref()
        .filter(|c| c.endpoint.as_ref() != Some(&endpoint));
    if options.dry_run {
        if plan.write {
            println!("Would write {UNIT_PATH}:\n\n{}", plan.unit);
        }
        if plan.restart {
            println!("Would enable and start {UNIT}");
        }
        if let Some(c) = register {
            let old = registered.unwrap_or("none");
            println!(
                "Would change the proxy endpoint of {} from {old} to {endpoint}",
                c.node_id
            );
        }
        if !plan.write && !plan.restart && register.is_none() {
            println!("Nothing to do");
        }
        return Ok(true);
    }
    start(host, &plan).await?;
    wait_for(plan.listen).await?;
    let mut good = true;
    if let Some(c) = register {
        c.register(&endpoint).await?;
        println!("✓ the other nodes send through {endpoint} from now on");
    }
    if let Some(c) = &cluster {
        println!("Addresses of {}:", c.node_id);
        good = c.check_addresses(&endpoint).await;
    }
    let others = cluster.map(|c| c.others.join(", "));
    let others = others.filter(|o| !o.is_empty());
    println!(
        "\nThe proxy has no login. Let only the other nodes{} reach {endpoint}, for example with\n  \
         ufw allow proto tcp from NODE_IP to {} port {}",
        others.map_or(String::new(), |o| format!(" ({o})")),
        plan.listen.ip(),
        plan.listen.port()
    );
    Ok(good)
}

async fn status(host: &dyn Host, options: &Options) -> Result<bool, String> {
    let mut good = true;
    let mut tell = |ok: bool, text: String| {
        good &= ok;
        println!("{} {text}", if ok { "✓" } else { "✗" });
    };
    let unit = host.read(UNIT_PATH)?.filter(|u| is_ours(u));
    let service = if unit.is_some() { UNIT } else { MANUAL_UNIT };
    let active = host.is_active(service);
    match (unit.is_some() || active, active) {
        (false, _) => tell(
            false,
            "no proxy is set up: run `sudo iris proxy install`".into(),
        ),
        (true, true) => tell(true, format!("{service} is running")),
        (true, false) => tell(
            false,
            format!("{service} is not running: see `journalctl -u {service}`"),
        ),
    }
    let listen = unit.as_deref().and_then(listen_of).map(|l| l.to_string());
    let cluster = if options.no_register {
        None
    } else {
        match Cluster::load(host, options).await {
            Ok(cluster) => Some(cluster),
            Err(problem) => {
                tell(false, problem);
                None
            }
        }
    };
    let registered = cluster.as_ref().and_then(|c| c.endpoint.clone());
    if let Some(c) = &cluster {
        match (&registered, &listen) {
            (None, _) => tell(
                false,
                format!("{} has no proxy endpoint in the cluster", c.node_id),
            ),
            (Some(r), Some(l)) if r != l => tell(
                false,
                format!("the other nodes use {r}, but the proxy listens on {l}"),
            ),
            (Some(r), _) => tell(true, format!("the other nodes use {r}")),
        }
    }
    if let Some(endpoint) = registered.or(listen) {
        let answer = answers(&endpoint).await;
        let works = answer.state == RouteState::Works;
        tell(works, format!("{endpoint}: {}", answer.detail));
        if let Some(c) = cluster.as_ref().filter(|_| works) {
            println!("Addresses of {}:", c.node_id);
            good &= c.check_addresses(&endpoint).await;
        }
    }
    Ok(good)
}

fn uninstall(host: &dyn Host, options: &Options) -> Result<bool, String> {
    match host.read(UNIT_PATH)? {
        None => {
            println!("Nothing to do: Iris has not set up a proxy here");
            return Ok(true);
        }
        Some(unit) if !is_ours(&unit) => {
            return Err(format!("{UNIT_PATH} was not written by Iris"));
        }
        Some(_) => {}
    }
    if options.dry_run {
        println!("Would stop {UNIT} and remove {UNIT_PATH}");
        return Ok(true);
    }
    systemctl(&["disable", "--now", "--quiet", UNIT])?;
    std::fs::remove_file(UNIT_PATH).map_err(|e| format!("{UNIT_PATH}: {e}"))?;
    systemctl(&["daemon-reload"])?;
    println!(
        "✓ removed {UNIT}\nThe other nodes cannot send from the addresses of this host any more. \
         Give its VMTAs another owner node, or enter another proxy under Operations → Cluster \
         Health."
    );
    Ok(true)
}
