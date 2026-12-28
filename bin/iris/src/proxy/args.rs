//! The command line of `iris proxy`.

use std::net::SocketAddr;

pub const USAGE: &str = "\
Sets up kumo-proxy on this node, so that the other nodes can send from its addresses.

  iris proxy install [--listen IP:PORT] [--allow-public] [--no-register] [--dry-run]
  iris proxy status
  iris proxy uninstall [--dry-run]

  --listen IP:PORT   where the other nodes reach the proxy (default: the private address of
                     this host, port 5000)
  --allow-public     listen on a public address. The proxy has no login: use a firewall
  --no-register      only set up the service; for a host without Iris
  --dry-run          show what would be done
  --config FILE      default /etc/iris/iris.yaml
  --env-file FILE    default /etc/iris/iris.env; variables that are set already win";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Install,
    Status,
    Uninstall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub action: Action,
    pub listen: Option<SocketAddr>,
    pub allow_public: bool,
    pub no_register: bool,
    pub dry_run: bool,
    pub config: String,
    pub env_file: String,
}

/// `args` without `proxy`.
pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut args = args.iter();
    let action = match args.next().map(String::as_str) {
        Some("install") => Action::Install,
        Some("status") => Action::Status,
        Some("uninstall") => Action::Uninstall,
        Some(other) => return Err(format!("unknown command: {other}")),
        None => return Err("a command is missing".into()),
    };
    let mut options = Options {
        action,
        listen: None,
        allow_public: false,
        no_register: false,
        dry_run: false,
        config: "/etc/iris/iris.yaml".into(),
        env_file: "/etc/iris/iris.env".into(),
    };
    while let Some(arg) = args.next() {
        let (name, given) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = || {
            let next = given.clone().or_else(|| args.next().cloned());
            next.ok_or_else(|| format!("{name} needs a value"))
        };
        match name {
            "--listen" if action == Action::Install => {
                let text = value()?;
                let address = text.parse();
                options.listen =
                    Some(address.map_err(|_| format!("--listen {text} is not IP:PORT"))?);
            }
            "--config" => options.config = value()?,
            "--env-file" => options.env_file = value()?,
            "--allow-public" if action == Action::Install => options.allow_public = true,
            "--no-register" if action != Action::Uninstall => options.no_register = true,
            "--dry-run" if action != Action::Status => options.dry_run = true,
            _ => return Err(format!("unknown option: {arg}")),
        }
    }
    Ok(options)
}

/// The variables of Iris in a systemd environment file. Not others: the user `iris` may be
/// able to write the file, and root must not take a `PATH` from it.
pub fn env_file(text: &str) -> Vec<(String, String)> {
    let unquoted = |v: &str| {
        let v = v.trim();
        let inner = ['"', '\'']
            .iter()
            .find_map(|q| v.strip_prefix(*q)?.strip_suffix(*q));
        inner.unwrap_or(v).to_string()
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with(['#', ';']))
        .filter_map(|l| l.split_once('='))
        .map(|(name, value)| (name.trim().to_string(), unquoted(value)))
        .filter(|(name, _)| name.starts_with("IRIS_"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(line: &str) -> Result<Options, String> {
        let args: Vec<String> = line.split_whitespace().map(Into::into).collect();
        parse(&args)
    }

    #[test]
    fn options() {
        let o = parsed("install --listen=10.0.0.1:5000 --dry-run --config x.yaml").unwrap();
        assert_eq!(o.listen, Some("10.0.0.1:5000".parse().unwrap()));
        assert!(o.dry_run && !o.allow_public && !o.no_register);
        assert_eq!(o.config, "x.yaml");
        assert_eq!(parsed("status").unwrap().action, Action::Status);
        for bad in [
            "",
            "instal",
            "install --listen",
            "install --listen host:5000",
            "status --dry-run",
            "uninstall --listen 10.0.0.1:5000",
            "install extra",
        ] {
            assert!(parsed(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn environment_files() {
        let text =
            "# note\n IRIS_A=1\nIRIS_B=\"x = y\"\nIRIS_C='z'\n\n;IRIS_D=4\nnothing\nIRIS_E=\n\
                    PATH=/tmp\nLD_PRELOAD=/tmp/x.so\n";
        let found = env_file(text);
        let found: Vec<_> = found.iter().map(|(n, v)| (&n[..], &v[..])).collect();
        assert_eq!(
            found,
            [
                ("IRIS_A", "1"),
                ("IRIS_B", "x = y"),
                ("IRIS_C", "z"),
                ("IRIS_E", "")
            ]
        );
    }
}
