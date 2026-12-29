//! The command line of `iris database`.

pub const USAGE: &str = "\
Keeps copies of the database of Iris on one or two other nodes, and switches to them.

  sudo iris database prepare      on the primary: lets the standbys connect
  sudo iris database standby      on each other server: copies the database and follows it
       iris database status       which server is the primary, and whether the others follow
  sudo iris database promote      on the standby, if the primary is lost: makes it the primary
  sudo iris database rejoin       on the lost primary, when it is back: makes it the standby
  sudo iris database switchover   on the primary, before maintenance: makes another one the primary

With three servers, Iris can switch by itself when the primary is lost:

  sudo iris database auto on      turns this on, once all three servers are ready
  sudo iris database auto off     turns it off; with --force also in the middle of a switch
  sudo iris database repair       on a server that does not follow: Iris runs this by itself

  --yes              do not ask
  --dry-run          only show what would be done
  --restart          prepare: restart PostgreSQL if that is needed
  --replace          standby: also if PostgreSQL here holds other databases; they are kept in
                     a folder beside the new data
  --force            promote: also if the primary may still run; auto off: see above
  --config FILE      default /etc/iris/iris.yaml
  --env-file FILE    default /etc/iris/iris.env; variables that are set already win

All servers must be in data.database.hosts (IRIS_DATABASE_HOSTS). See docs/standby-database.md";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Prepare,
    Standby,
    Status,
    Promote,
    Rejoin,
    Switchover,
    AutoOn,
    AutoOff,
    /// Without questions, for the service that Iris starts.
    Repair,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub action: Action,
    pub yes: bool,
    pub dry_run: bool,
    pub restart: bool,
    pub replace: bool,
    pub force: bool,
    pub config: String,
    pub env_file: String,
}

/// `args` without `database`.
pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut args = args.iter();
    let action = match args.next().map(String::as_str) {
        Some("prepare") => Action::Prepare,
        Some("standby") => Action::Standby,
        Some("status") => Action::Status,
        Some("promote") => Action::Promote,
        Some("rejoin") => Action::Rejoin,
        Some("switchover") => Action::Switchover,
        Some("repair") => Action::Repair,
        Some("auto") => match args.next().map(String::as_str) {
            Some("on") => Action::AutoOn,
            Some("off") => Action::AutoOff,
            _ => return Err("use `auto on` or `auto off`; `status` shows what is set".into()),
        },
        Some(other) => return Err(format!("unknown command: {other}")),
        None => return Err("a command is missing".into()),
    };
    let mut options = Options {
        action,
        yes: action == Action::Repair,
        dry_run: false,
        restart: false,
        replace: false,
        force: false,
        config: "/etc/iris/iris.yaml".into(),
        env_file: "/etc/iris/iris.env".into(),
    };
    while let Some(arg) = args.next() {
        let (name, given) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        let flag = given.is_none();
        let mut value = || {
            let next = given.clone().or_else(|| args.next().cloned());
            next.ok_or_else(|| format!("{name} needs a value"))
        };
        match name {
            "--config" => options.config = value()?,
            "--env-file" => options.env_file = value()?,
            "--yes" if flag && action != Action::Status => options.yes = true,
            "--dry-run" if flag && action != Action::Status => options.dry_run = true,
            "--restart" if flag && action == Action::Prepare => options.restart = true,
            "--replace" if flag && action == Action::Standby => options.replace = true,
            "--force" if flag && matches!(action, Action::Promote | Action::AutoOff) => {
                options.force = true
            }
            _ => return Err(format!("unknown option: {arg}")),
        }
    }
    Ok(options)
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
        let o = parsed("promote --force --yes --config=x.yaml").unwrap();
        assert!(o.force && o.yes && !o.dry_run);
        assert_eq!((o.action, o.config.as_str()), (Action::Promote, "x.yaml"));
        assert!(parsed("standby --replace").unwrap().replace);
        assert_eq!(parsed("auto on --yes").unwrap().action, Action::AutoOn);
        assert!(parsed("auto off --force").unwrap().force);
        for bad in [
            "",
            "auto",
            "auto maybe",
            "auto on --force",
            "promot",
            "status --yes",
            "rejoin --force",
            "promote --replace",
            "promote --force=no",
            "standby --config",
            "standby extra",
        ] {
            assert!(parsed(bad).is_err(), "{bad}");
        }
    }
}
