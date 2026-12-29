//! What the command needs of the machine.

use std::net::{IpAddr, SocketAddr, TcpListener};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::Command;

/// Not looked up in `PATH`, because this runs as root.
const SYSTEMCTL: &str = "/usr/bin/systemctl";

pub trait Host {
    fn is_root(&self) -> bool;
    fn exists(&self, path: &str) -> bool;
    /// `None` if there is no such file.
    fn read(&self, path: &str) -> Result<Option<String>, String>;
    /// Interface and address.
    fn addresses(&self) -> Vec<(String, IpAddr)>;
    fn port_is_free(&self, address: SocketAddr) -> bool;
    fn is_active(&self, unit: &str) -> bool;
}

pub struct Machine;

/// Runs `systemctl`; its message if it fails.
pub fn systemctl(args: &[&str]) -> Result<(), String> {
    let run = Command::new(SYSTEMCTL).args(args).output();
    let done = run.map_err(|e| format!("systemctl could not be started: {e}"))?;
    if done.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&done.stderr);
    Err(format!("systemctl {}: {}", args.join(" "), message.trim()))
}

impl Host for Machine {
    fn is_root(&self) -> bool {
        std::fs::metadata("/proc/self").is_ok_and(|m| m.uid() == 0)
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn read(&self, path: &str) -> Result<Option<String>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                Err(format!("{path} cannot be read without root: use sudo"))
            }
            Err(e) => Err(format!("{path} cannot be read: {e}")),
        }
    }

    fn addresses(&self) -> Vec<(String, IpAddr)> {
        let networks = sysinfo::Networks::new_with_refreshed_list();
        let mut all: Vec<_> = networks
            .iter()
            .flat_map(|(name, n)| {
                let ips = n.ip_networks().iter();
                ips.map(|i| (name.clone(), i.addr)).collect::<Vec<_>>()
            })
            .collect();
        all.sort();
        all
    }

    fn port_is_free(&self, address: SocketAddr) -> bool {
        TcpListener::bind(address).is_ok()
    }

    fn is_active(&self, unit: &str) -> bool {
        systemctl(&["is-active", "--quiet", unit]).is_ok()
    }
}

/// Replaces a file of systemd in one step.
pub fn write_unit(path: &str, text: &str) -> Result<(), String> {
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

/// A property of a unit; empty if there is no such unit.
pub fn unit_property(unit: &str, name: &str) -> String {
    let run = Command::new(SYSTEMCTL)
        .args(["show", "--value", "-p", name, unit])
        .output();
    run.map(|done| String::from_utf8_lossy(&done.stdout).trim().to_string())
        .unwrap_or_default()
}
