//! Decides what `iris proxy install` does, before anything is changed.

use std::net::{IpAddr, SocketAddr};

use super::args::Options;
use crate::host::Host;

pub const BINARY: &str = "/opt/kumomta/sbin/proxy-server";
pub const UNIT: &str = "iris-kumo-proxy.service";
pub const UNIT_PATH: &str = "/etc/systemd/system/iris-kumo-proxy.service";
/// The name in KumoMTA's own instructions.
pub const MANUAL_UNIT: &str = "kumoproxy.service";
const MARK: &str = "# Written by `iris proxy install`. Changes are lost when it runs again.";
const PORT: u16 = 5000;
const EXEC: &str = "ExecStart=/opt/kumomta/sbin/proxy-server --listen ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub listen: SocketAddr,
    pub unit: String,
    /// The file is not like this yet.
    pub write: bool,
    pub restart: bool,
}

fn unit(listen: SocketAddr) -> String {
    format!(
        "{MARK}
[Unit]
Description=kumo-proxy: lets the other nodes send from the addresses of this one
After=network-online.target
Wants=network-online.target
# The address may appear late.
StartLimitIntervalSec=0

[Service]
Type=simple
User=kumod
Group=kumod
# The proxy keeps an id, by default in the folder of KumoMTA, which it must not change.
StateDirectory=iris-kumo-proxy
Environment=KUMO_NODE_ID_PATH=/var/lib/iris-kumo-proxy/nodeid
{EXEC}{listen}
Restart=always
RestartSec=2
LimitNOFILE=1048576
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true

[Install]
WantedBy=multi-user.target
"
    )
}

pub fn is_ours(unit: &str) -> bool {
    unit.starts_with(MARK)
}

/// How to let another node in, for the firewall of this host.
pub fn firewall_hint(host: &dyn Host, listen: SocketAddr) -> String {
    let (ip, port) = (listen.ip(), listen.port());
    if host.exists("/usr/sbin/ufw") || !host.exists("/etc/nftables.conf") {
        return format!("  ufw allow proto tcp from NODE_IP to {ip} port {port}");
    }
    let family = if ip.is_ipv4() { "ip" } else { "ip6" };
    format!(
        "  {family} saddr NODE_IP tcp dport {port} accept\n\
         in the chain `input` of /etc/nftables.conf, then\n  \
         nft -c -f /etc/nftables.conf && systemctl restart nftables"
    )
}

/// Where a service that we wrote listens.
pub fn listen_of(unit: &str) -> Option<SocketAddr> {
    let line = unit.lines().find_map(|l| l.strip_prefix(EXEC))?;
    line.trim().parse().ok()
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        // With the addresses of RFC 6598, which some providers and VPNs use.
        IpAddr::V4(ip) => ip.is_private() || (ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64),
        IpAddr::V6(ip) => ip.segments()[0] & 0xfe00 == 0xfc00,
    }
}

/// Bridges of containers, which no other node can reach.
fn is_virtual(interface: &str) -> bool {
    ["docker", "br-", "veth", "virbr", "cni", "lo"]
        .iter()
        .any(|p| interface.starts_with(p))
}

fn default_listen(host: &dyn Host, registered: Option<&str>) -> Result<SocketAddr, String> {
    let all = host.addresses();
    let known: Option<SocketAddr> = registered.and_then(|e| e.parse().ok());
    if let Some(known) = known.filter(|k| all.iter().any(|(_, ip)| *ip == k.ip())) {
        return Ok(known);
    }
    let private: Vec<IpAddr> = all
        .iter()
        .filter(|(name, ip)| !is_virtual(name) && ip.is_ipv4() && is_private(*ip))
        .map(|(_, ip)| *ip)
        .collect();
    match private[..] {
        [ip] => Ok(SocketAddr::new(ip, PORT)),
        [] => Err("this host has no private address; choose one with --listen IP:PORT".into()),
        _ => {
            let names: Vec<_> = private.iter().map(ToString::to_string).collect();
            Err(format!(
                "this host has several private addresses ({}); choose the one that the other \
                 nodes reach with --listen IP:{PORT}",
                names.join(", ")
            ))
        }
    }
}

fn check_address(host: &dyn Host, options: &Options, listen: SocketAddr) -> Result<(), String> {
    let ip = listen.ip();
    if ip.is_unspecified() || listen.port() == 0 {
        return Err("--listen needs the address and port that the other nodes use".into());
    }
    if ip.is_loopback() && !options.no_register {
        return Err(format!("no other node can reach {listen}"));
    }
    if !host.addresses().iter().any(|(_, own)| *own == ip) {
        return Err(format!("this host does not have the address {ip}"));
    }
    if !is_private(ip) && !ip.is_loopback() && !options.allow_public {
        return Err(format!(
            "{ip} is a public address. The proxy has no login: whoever reaches it can send from \
             the addresses of this host. Use a private address, or limit access with a firewall \
             and add --allow-public"
        ));
    }
    Ok(())
}

/// `registered` is the endpoint that the cluster knows.
pub fn plan(host: &dyn Host, options: &Options, registered: Option<&str>) -> Result<Plan, String> {
    if !host.exists(BINARY) {
        return Err(format!(
            "{BINARY} is missing. It comes with KumoMTA: install the package `kumomta` first. \
             KumoMTA itself need not run"
        ));
    }
    if !host.exists("/run/systemd/system") {
        return Err("this host does not use systemd; start the proxy in your own way".into());
    }
    let present = host.read(UNIT_PATH)?;
    if present.as_deref().is_some_and(|u| !is_ours(u)) {
        return Err(format!(
            "{UNIT_PATH} was not written by Iris; remove it first"
        ));
    }
    let manual = format!("/etc/systemd/system/{MANUAL_UNIT}");
    if host.exists(&manual) {
        return Err(format!(
            "the proxy was set up by hand as {MANUAL_UNIT}. Keep it, and only enter its address \
             under Operations → Cluster Health; or remove {manual} after \
             `systemctl disable --now {MANUAL_UNIT}`"
        ));
    }
    let current = present.as_deref().and_then(listen_of);
    let listen = match options.listen.or(current) {
        Some(listen) => listen,
        None => default_listen(host, registered)?,
    };
    check_address(host, options, listen)?;
    let active = host.is_active(UNIT);
    if !(active && current == Some(listen)) && !host.port_is_free(listen) {
        return Err(format!(
            "something else listens on {listen}; choose another port with --listen"
        ));
    }
    let unit = unit(listen);
    let write = present.as_deref() != Some(unit.as_str());
    Ok(Plan {
        listen,
        unit,
        write,
        restart: write || !active,
    })
}

#[cfg(test)]
mod tests {
    use super::super::args::parse;
    use super::*;
    use std::collections::HashMap;

    struct Fake {
        files: HashMap<String, String>,
        addresses: Vec<(String, IpAddr)>,
        busy: bool,
        active: bool,
    }

    impl Host for Fake {
        fn is_root(&self) -> bool {
            true
        }
        fn exists(&self, path: &str) -> bool {
            self.files.contains_key(path)
        }
        fn read(&self, path: &str) -> Result<Option<String>, String> {
            Ok(self.files.get(path).cloned())
        }
        fn addresses(&self) -> Vec<(String, IpAddr)> {
            self.addresses.clone()
        }
        fn port_is_free(&self, _: SocketAddr) -> bool {
            !self.busy
        }
        fn is_active(&self, _: &str) -> bool {
            self.active
        }
    }

    fn host() -> Fake {
        let address = |name: &str, ip: &str| (name.to_string(), ip.parse().unwrap());
        Fake {
            files: [BINARY, "/run/systemd/system"]
                .map(|p| (p.to_string(), String::new()))
                .into(),
            addresses: vec![
                address("docker0", "172.17.0.1"),
                address("eth0", "203.0.113.5"),
                address("eth1", "10.0.0.5"),
                address("lo", "127.0.0.1"),
            ],
            busy: false,
            active: false,
        }
    }

    fn planned(host: &Fake, line: &str, registered: Option<&str>) -> Result<Plan, String> {
        let args: Vec<String> = line.split_whitespace().map(Into::into).collect();
        plan(host, &parse(&args).unwrap(), registered)
    }

    #[test]
    fn the_hint_fits_the_firewall_of_the_host() {
        let listen = "10.0.0.5:5000".parse().unwrap();
        let mut h = host();
        assert!(firewall_hint(&h, listen).contains("ufw allow"));
        h.files.insert("/etc/nftables.conf".into(), String::new());
        let nft = firewall_hint(&h, listen);
        assert!(nft.contains("ip saddr NODE_IP tcp dport 5000 accept"));
        let v6 = firewall_hint(&h, "[fd00::5]:5000".parse().unwrap());
        assert!(v6.contains("ip6 saddr"));
        h.files.insert("/usr/sbin/ufw".into(), String::new());
        assert!(firewall_hint(&h, listen).contains("ufw allow"));
    }

    #[test]
    fn the_private_address_is_used_and_the_second_run_changes_nothing() {
        let mut h = host();
        let first = planned(&h, "install", None).unwrap();
        assert_eq!(first.listen.to_string(), "10.0.0.5:5000");
        assert!(first.write && first.restart);
        assert!(is_ours(&first.unit) && first.unit.contains("User=kumod"));
        assert!(first
            .unit
            .contains("KUMO_NODE_ID_PATH=/var/lib/iris-kumo-proxy/"));
        assert_eq!(listen_of(&first.unit), Some(first.listen));

        h.files.insert(UNIT_PATH.into(), first.unit.clone());
        (h.active, h.busy) = (true, true);
        let again = planned(&h, "install", None).unwrap();
        assert!(!again.write && !again.restart);
        // It keeps what was chosen, and does not take a port of others.
        h.busy = false;
        let moved = planned(&h, "install --listen 10.0.0.5:5001", None).unwrap();
        assert!(moved.write && moved.restart);
        h.busy = true;
        assert!(planned(&h, "install --listen 10.0.0.5:5001", None).is_err());
    }

    #[test]
    fn the_registered_endpoint_comes_first() {
        let h = host();
        let listen = |registered| {
            planned(&h, "install", registered)
                .unwrap()
                .listen
                .to_string()
        };
        assert_eq!(listen(Some("10.0.0.5:6000")), "10.0.0.5:6000");
        // Of a name, or of another host.
        assert_eq!(listen(Some("n1.test:6000")), "10.0.0.5:5000");
        assert_eq!(listen(Some("10.0.0.9:6000")), "10.0.0.5:5000");
    }

    #[test]
    fn it_refuses_what_would_do_harm() {
        let refused = |h: &Fake, line: &str| planned(h, line, None).unwrap_err();
        let h = host();
        assert!(refused(&h, "install --listen 203.0.113.5:5000").contains("public"));
        assert!(planned(&h, "install --listen 203.0.113.5:5000 --allow-public", None).is_ok());
        assert!(refused(&h, "install --listen 0.0.0.0:5000 --allow-public").contains("other nodes"));
        assert!(refused(&h, "install --listen 127.0.0.1:5000").contains("no other node"));
        assert!(refused(&h, "install --listen 10.0.0.6:5000").contains("does not have"));

        let mut several = host();
        several
            .addresses
            .push(("eth2".into(), "10.1.0.5".parse().unwrap()));
        assert!(refused(&several, "install").contains("10.0.0.5, 10.1.0.5"));
        let mut no_package = host();
        no_package.files.remove(BINARY);
        assert!(refused(&no_package, "install").contains("kumomta"));
        for (file, reason) in [
            (UNIT_PATH, "not written by Iris"),
            ("/etc/systemd/system/kumoproxy.service", "by hand"),
        ] {
            let mut foreign = host();
            foreign.files.insert(file.into(), "[Unit]".into());
            assert!(refused(&foreign, "install").contains(reason));
        }
    }
}
