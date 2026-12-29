//! The command line of `iris database`.

pub const USAGE: &str = "\
Keeps a second copy of the database of Iris on another node, and switches to it.

  sudo iris database prepare      on the primary: lets the standby connect
  sudo iris database standby      on the second server: copies the database and follows it
       iris database status       which server is the primary, and whether the standby follows
  sudo iris database promote      on the standby, if the primary is lost: makes it the primary
  sudo iris database rejoin       on the lost primary, when it is back: makes it the standby
  sudo iris database switchover   on the primary, before maintenance: swaps both

  --yes              do not ask
  --dry-run          only show what would be done
  --restart          prepare: restart PostgreSQL if that is needed
  --replace          standby: also if PostgreSQL here holds other databases; they are kept in
                     a folder beside the new data
  --force            promote: also if the primary may still run
  --config FILE      default /etc/iris/iris.yaml
  --env-file FILE    default /etc/iris/iris.env; variables that are set already win

Both servers must be in data.database.hosts (IRIS_DATABASE_HOSTS). See docs/standby-database.md";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Prepare,
    Standby,
    Status,
    Promote,
    Rejoin,
    Switchover,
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
        Some(other) => return Err(format!("unknown command: {other}")),
        None => return Err("a command is missing".into()),
    };
    let mut options = Options {
        action,
        yes: false,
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
            "--force" if flag && action == Action::Promote => options.force = true,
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
        for bad in [
            "",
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
