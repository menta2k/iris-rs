//! What lets Iris start the repair of the database server on its node, and nothing else.

use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

use iris_cluster::switch::REPAIR_SOCKET;

use super::args::Options;
use crate::host::{systemctl, write_unit};

const SOCKET_UNIT: &str = "iris-database-repair.socket";
const SOCKET_PATH: &str = "/etc/systemd/system/iris-database-repair.socket";
/// `/etc/iris` belongs to Iris itself. What runs as root must not read what Iris can change, so
/// it has a copy that only an administrator renews.
const FOLDER: &str = "/etc/iris-database";
const CONFIG: &str = "/etc/iris-database/iris.yaml";
const ENV_FILE: &str = "/etc/iris-database/iris.env";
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
fn service() -> String {
    format!(
        "# Written by `iris database`; do not change.
[Unit]
Description=Repairs the database server on this node for Iris
CollectMode=inactive-or-failed

[Service]
Type=oneshot
ExecStart=/usr/bin/iris database repair --config {CONFIG} --env-file {ENV_FILE}
StandardInput=socket
StandardOutput=journal
StandardError=journal
"
    )
}

/// Only root can read the copy, from its first moment.
fn keep(from: &str, to: &str) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{to} cannot be written: {e}");
    let text = std::fs::read(from).map_err(|e| format!("{from}: {e}"))?;
    let new = format!("{to}.new");
    let _ = std::fs::remove_file(&new);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)
        .map_err(failed)?;
    file.write_all(&text).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    std::fs::rename(&new, to).map_err(failed)
}

pub fn install(options: &Options) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{FOLDER}: {e}");
    std::fs::create_dir_all(FOLDER).map_err(failed)?;
    let own = std::fs::symlink_metadata(FOLDER).map_err(failed)?;
    if !own.is_dir() || own.uid() != 0 {
        return Err(format!("{FOLDER} must be a folder of root"));
    }
    std::fs::set_permissions(FOLDER, std::fs::Permissions::from_mode(0o700)).map_err(failed)?;
    keep(&options.config, CONFIG)?;
    if std::path::Path::new(&options.env_file).exists() {
        keep(&options.env_file, ENV_FILE)?;
    }
    write_unit(SERVICE_PATH, &service())?;
    write_unit(SOCKET_PATH, &socket())?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--quiet", SOCKET_UNIT])?;
    systemctl(&["restart", SOCKET_UNIT])?;
    println!("✓ Iris may repair the database server on this node, and nothing else");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_service_reads_nothing_that_iris_can_change() {
        let text = service();
        assert!(text.contains(
            "ExecStart=/usr/bin/iris database repair --config /etc/iris-database/iris.yaml \
             --env-file /etc/iris-database/iris.env\n"
        ));
        assert!(!text.contains('%'), "no part of the connection");
        assert!(socket().contains("SocketMode=0660"));
    }

    #[test]
    fn only_the_owner_can_read_the_copy() {
        let dir = std::env::temp_dir().join(format!("iris-units-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
        std::fs::write(path("a"), "secret").unwrap();
        for _ in 0..2 {
            keep(&path("a"), &path("b")).unwrap();
        }
        assert_eq!(std::fs::read(path("b")).unwrap(), b"secret");
        let mode = std::fs::metadata(path("b")).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
