//! Decides what `iris kumomta install` does, before anything is changed.

use iris_mta::inspect::{mentions, policy_of, DEFAULT_POLICY, KUMOD};

use super::args::Options;
use crate::host::Host;
use crate::service_config::env_file;

/// Folders below it belong to the user of KumoMTA.
pub const ETC: &str = "/opt/kumomta/etc";
/// The policy that comes with KumoMTA.
pub const SHIPPED: &str = "/opt/kumomta/share/minimal-init.lua";
pub const BEFORE: &str = "/opt/kumomta/etc/policy/init.lua.before-iris";
pub const SOCKET_UNIT: &str = "iris-kumomta-restart.socket";
pub const SOCKET: &str = "/run/iris-kumomta-restart.sock";
/// Below [`ETC`]: passwords that Iris writes and KumoMTA reads.
pub const SECRETS: &str = "iris-secrets";
const SMTP_AUTH: &str = "/opt/kumomta/etc/iris-secrets/smtp-auth.env";
const WEBHOOKS: &str = "/opt/kumomta/etc/iris-secrets/webhooks.env";
const MARK: &str = "Written by `iris kumomta install`. Changes are lost when it runs again.";

pub const SOCKET_PATH: &str = "/etc/systemd/system/iris-kumomta-restart.socket";
pub const RESTART_PATH: &str = "/etc/systemd/system/iris-kumomta-restart@.service";
pub const IRIS_PATH: &str = "/etc/systemd/system/iris.service.d/20-kumomta.conf";
pub const UNITS: [&str; 3] = [SOCKET_PATH, RESTART_PATH, IRIS_PATH];

/// What is known about the installed services.
#[derive(Debug, Clone, Default)]
pub struct Installed {
    /// `ExecStart` of KumoMTA; empty if there is no such service.
    pub kumomta_start: String,
    pub config_path: String,
    pub smtp_auth_env: String,
    pub webhook_env: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loader {
    pub text: String,
    /// The present policy is kept as [`BEFORE`].
    pub keep: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The name of the folder of the generated policy, below [`ETC`].
    pub folder: String,
    /// `None`: KumoMTA gets the generated policy already.
    pub loader: Option<Loader>,
    /// Somebody else has connected them, so that KumoMTA gets passwords only from them.
    pub foreign: bool,
    /// Files to write.
    pub units: Vec<(&'static str, String)>,
}

pub fn is_ours(text: &str) -> bool {
    text.lines().next().is_some_and(|l| l.ends_with(MARK))
}

/// Where the Proxmox installer let Iris put the policy as long as there was no KumoMTA.
pub const UNCONNECTED: &str = "/var/lib/iris/iris_generated.lua";
pub const GENERATED: &str = "/opt/kumomta/etc/policy/iris_generated.lua";

/// The folder below [`ETC`]. Root changes the rights of this folder, so it cannot be any.
fn folder_of(config_path: &str) -> Result<String, String> {
    let plain = |t: &str| {
        !t.is_empty()
            && !t.starts_with('.')
            && t.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    };
    let parts: Vec<&str> = config_path
        .strip_prefix(ETC)
        .and_then(|p| p.strip_prefix('/'))
        .map(|p| p.split('/').collect())
        .unwrap_or_default();
    match parts[..] {
        [folder, file] if plain(folder) && plain(file) && file.ends_with(".lua") => {
            Ok(folder.into())
        }
        _ => Err(format!(
            "kumomta.config_path is {config_path}. It must be like \
             {GENERATED}, because KumoMTA notices changes only there"
        )),
    }
}

/// The passwords are not handed over as variables of the service: older packages of KumoMTA
/// start it as root, and Iris could then run anything as root.
const GETENV: &str = r"-- Passwords are not part of the generated policy. Iris writes them there.
local getenv = os.getenv
os.getenv = function(name)
  if name:match('^IRIS_SMTP_PW_%d+$') or name:match('^IRIS_WEBHOOK_SECRET_%d+$') then
    for _, path in ipairs { SECRET_FILES } do
      local file = io.open(path)
      if file then
        for line in file:lines() do
          local value = line:match('^' .. name .. '=(.*)$')
          if value then
            file:close()
            return value
          end
        end
        file:close()
      end
    end
  end
  return getenv(name)
end
";

fn loader(config_path: &str, before: &str) -> String {
    let files = format!("'{SMTP_AUTH}', '{WEBHOOKS}'");
    let getenv = GETENV.replace("SECRET_FILES", &files);
    format!(
        "-- {MARK}
-- KumoMTA runs the configuration that Iris generates. Change it in Iris, not here.
{getenv}
local generated = '{config_path}'
local file = io.open(generated)
if file then
  file:close()
  dofile(generated)
else
  -- Until Iris has applied one: as before.
  dofile '{before}'
end
"
    )
}

/// `Err` with a reason, or whether the connection is of somebody else, and what to write.
fn loader_plan(
    host: &dyn Host,
    options: &Options,
    at: &Installed,
) -> Result<(bool, Option<Loader>), String> {
    let words: Vec<String> = at
        .kumomta_start
        .split_whitespace()
        .map(Into::into)
        .collect();
    let policy = policy_of(&words);
    if policy == at.config_path {
        return Ok((true, None));
    }
    let present = host.read(&policy)?;
    let ours = present.as_deref().is_some_and(is_ours);
    if !ours
        && present
            .as_deref()
            .is_some_and(|t| mentions(t, &at.config_path))
    {
        return Ok((true, None));
    }
    if policy != DEFAULT_POLICY {
        return Err(format!(
            "kumomta.service starts KumoMTA with --policy {policy}, not with {DEFAULT_POLICY}. \
             Let that file load {}, or remove the change of the service",
            at.config_path
        ));
    }
    let kept = host.exists(BEFORE);
    let keep = present.is_some() && !ours;
    if keep {
        if kept {
            return Err(format!(
                "both {DEFAULT_POLICY} and {BEFORE} exist; move the one that you do not need away"
            ));
        }
        if present != host.read(SHIPPED)? && !options.replace {
            return Err(format!(
                "{DEFAULT_POLICY} is not the one that comes with KumoMTA. Iris replaces it: \
                 enter what you need of it in Iris, then add --replace. It is kept as {BEFORE}"
            ));
        }
    }
    let before = if keep || kept { BEFORE } else { SHIPPED };
    let text = loader(&at.config_path, before);
    let changed = present.as_ref() != Some(&text);
    Ok((false, changed.then_some(Loader { text, keep })))
}

fn units(at: &Installed, folder: &str, foreign: bool) -> Vec<(&'static str, String)> {
    let all = [
        ("SMTP_AUTH", &at.smtp_auth_env, SMTP_AUTH),
        ("WEBHOOK_SECRET", &at.webhook_env, WEBHOOKS),
    ];
    // The operator may have chosen another place, and then has also told KumoMTA.
    let variables: String = all
        .iter()
        .filter(|(_, chosen, ours)| !foreign && (chosen.is_empty() || chosen == ours))
        .map(|(name, _, ours)| format!("Environment=IRIS_KUMOMTA_{name}_ENV_PATH={ours}\n"))
        .collect();
    let socket = format!(
        "# {MARK}
[Unit]
Description=Lets Iris restart KumoMTA

[Socket]
ListenStream={SOCKET}
SocketUser=root
SocketGroup=iris
SocketMode=0660
Accept=yes
MaxConnections=1
RemoveOnStop=yes

[Install]
WantedBy=sockets.target
"
    );
    // What Iris sends is not read: a connection can only restart KumoMTA.
    let restart = format!(
        "# {MARK}
[Unit]
Description=Restarts KumoMTA for Iris
CollectMode=inactive-or-failed

[Service]
Type=oneshot
ExecStart=/bin/sh -c '/usr/bin/systemctl reset-failed kumomta.service 2>/dev/null; if m=$$(/usr/bin/systemctl restart kumomta.service 2>&1); then echo ok; else echo \"$$m\"; fi'
StandardInput=null
StandardOutput=socket
"
    );
    let iris = format!(
        "# {MARK}
[Service]
SupplementaryGroups=kumod
ReadWritePaths={ETC}/{folder} {ETC}/dkim {ETC}/tls {ETC}/{SECRETS}
Environment=IRIS_KUMOMTA_STUB=false
Environment=IRIS_KUMOMTA_CONFIG_PATH={}
{variables}",
        at.config_path
    );
    vec![
        (SOCKET_PATH, socket),
        (RESTART_PATH, restart),
        (IRIS_PATH, iris),
    ]
}

/// The environment file wins over what `install` writes.
fn check_env(text: &str, path: &str) -> Result<(), String> {
    let vars = env_file(text);
    let last = |name: &str| vars.iter().rev().find(|(n, _)| n == name);
    if last("IRIS_KUMOMTA_CONFIG_PATH").is_some_and(|(_, v)| v == UNCONNECTED) {
        return Err(format!(
            "{path} has IRIS_KUMOMTA_CONFIG_PATH={UNCONNECTED}: remove this line first"
        ));
    }
    match last("IRIS_KUMOMTA_STUB") {
        Some((_, v)) if !matches!(v.to_ascii_lowercase().as_str(), "false" | "0" | "no") => Err(
            format!("{path} has IRIS_KUMOMTA_STUB={v}: change it to false first"),
        ),
        _ => Ok(()),
    }
}

pub fn plan(host: &dyn Host, options: &Options, at: &Installed) -> Result<Plan, String> {
    if !host.exists(KUMOD) {
        return Err(format!(
            "{KUMOD} is missing: install the package `kumomta` first (https://docs.kumomta.com)"
        ));
    }
    if !host.exists("/run/systemd/system") {
        return Err("this host does not use systemd: see docs/kumomta-config.md".into());
    }
    if at.kumomta_start.trim().is_empty() {
        return Err("there is no service kumomta.service".into());
    }
    if let Some(text) = host.read(&options.env_file)? {
        check_env(&text, &options.env_file)?;
    }
    let folder = folder_of(&at.config_path)?;
    let (foreign, loader) = loader_plan(host, options, at)?;
    let mut changed = vec![];
    for (path, text) in units(at, &folder, foreign) {
        match host.read(path)? {
            Some(present) if present == text => {}
            Some(present) if !is_ours(&present) => {
                return Err(format!("{path} was not written by Iris"));
            }
            _ => changed.push((path, text)),
        }
    }
    Ok(Plan {
        folder,
        loader,
        foreign,
        units: changed,
    })
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
