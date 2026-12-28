//! The command line of `iris kumomta`.

pub const USAGE: &str = "\
Connects KumoMTA on this node with Iris: KumoMTA loads the policy that Iris generates, and Iris
may write that policy and restart KumoMTA.

  iris kumomta install [--replace] [--dry-run]
  iris kumomta status
  iris kumomta uninstall [--dry-run]

  --replace          also if somebody has changed the policy that KumoMTA loads now. It is kept
                     as init.lua.before-iris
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
    pub replace: bool,
    pub dry_run: bool,
    pub config: String,
    pub env_file: String,
}

/// `args` without `kumomta`.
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
        replace: false,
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
            "--config" => options.config = value()?,
            "--env-file" => options.env_file = value()?,
            "--replace" if action == Action::Install => options.replace = true,
            "--dry-run" if action != Action::Status => options.dry_run = true,
            _ => return Err(format!("unknown option: {arg}")),
        }
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        let parsed = |line: &str| {
            let args: Vec<String> = line.split_whitespace().map(Into::into).collect();
            parse(&args)
        };
        let o = parsed("install --replace --dry-run --config=x.yaml").unwrap();
        assert!(o.replace && o.dry_run && o.config == "x.yaml");
        assert_eq!(parsed("status").unwrap().action, Action::Status);
        for bad in [
            "",
            "setup",
            "status --dry-run",
            "uninstall --replace",
            "install --config",
        ] {
            assert!(parsed(bad).is_err(), "{bad}");
        }
    }
}
