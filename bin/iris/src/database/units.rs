//! What lets Iris start the repair of the database server on its node, and nothing else.

use iris_cluster::switch::REPAIR_SOCKET;

use super::args::Options;
use crate::host::{systemctl, write_unit};

const SOCKET_UNIT: &str = "iris-database-repair.socket";
const SOCKET_PATH: &str = "/etc/systemd/system/iris-database-repair.socket";
const SERVICE_PATH: &str = "/etc/systemd/system/iris-database-repair@.service";

fn socket() -> String {
    format!(
        "# Written by `iris database`; do not change.
[Unit]
Description=Lets Iris repair the database server on this node

[Socket]
ListenStream={REPAIR_SOCKET}
SocketUser=root
SocketGroup=iris
SocketMode=0660
Accept=yes
MaxConnections=1
RemoveOnStop=yes

[Install]
WantedBy=sockets.target
"
    )
}

/// What Iris sends is not read: a connection can only start this one task.
fn service(options: &Options) -> Result<String, String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_');
    for path in [&options.config, &options.env_file] {
        if !path.starts_with('/') || !path.chars().all(plain) {
            return Err(format!(
                "{path}: use the full path, without special characters"
            ));
        }
    }
    Ok(format!(
        "# Written by `iris database`; do not change.
[Unit]
Description=Repairs the database server on this node for Iris
CollectMode=inactive-or-failed

[Service]
Type=oneshot
ExecStart=/usr/bin/iris database repair --config {} --env-file {}
StandardInput=socket
StandardOutput=journal
StandardError=journal
",
        options.config, options.env_file
    ))
}

pub fn install(options: &Options) -> Result<(), String> {
    write_unit(SERVICE_PATH, &service(options)?)?;
    write_unit(SOCKET_PATH, &socket())?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--quiet", SOCKET_UNIT])?;
    systemctl(&["restart", SOCKET_UNIT])?;
    println!("✓ Iris may repair the database server on this node, and nothing else");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::args::parse;
    use super::*;

    #[test]
    fn the_service_has_no_input_of_the_caller() {
        let options = |line: &str| {
            let args: Vec<String> = line.split(' ').map(Into::into).collect();
            parse(&args).unwrap()
        };
        let text = service(&options("prepare")).unwrap();
        assert!(text.contains(
            "ExecStart=/usr/bin/iris database repair --config /etc/iris/iris.yaml \
             --env-file /etc/iris/iris.env\n"
        ));
        assert!(!text.contains('%'), "no part of the connection");
        assert!(service(&options("prepare --config /a$b")).is_err());
        assert!(service(&options("prepare --config iris.yaml")).is_err());
        assert!(socket().contains("SocketMode=0660"));
    }
}
