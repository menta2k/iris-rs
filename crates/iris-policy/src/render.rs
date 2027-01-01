//! Deterministic Lua rendering (spec FR-018, research §1). A sorted
//! [`ConfigSnapshot`] renders to byte-identical Lua via a minijinja template;
//! checksums and the lint gate are computed on the result.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};

use iris_core::entity::RoutingRule;
use iris_core::warmup::node_limit;
use iris_core::{ConfigSnapshot, DomainError, DomainResult, NodeIdentity, RenderedPolicy};
use minijinja::{context, Environment};

use crate::checksum::checksums;
use crate::lint::lint;

const TEMPLATE: &str = include_str!("templates/policy.lua.jinja");
const RETURN_ADDRESS: &str = include_str!("templates/return_address.lua.jinja");

/// Spec 007: a guarded submission listener for the allowed-From render view —
/// its key (see [`received_via`]) and its authorized `From:` domains.
#[derive(Debug, serde::Serialize)]
struct AllowedFromView {
    via: String,
    domains: Vec<String>,
}

/// Spec 016: a source with a limit per day.
#[derive(Debug, serde::Serialize)]
struct WarmupView {
    id: String,
    name: String,
    fallback: String,
}

/// Who may send mail to inbound routes.
#[derive(Debug, Default, serde::Serialize)]
struct InboundView {
    domains: Vec<RouteDomain>,
    /// Empty if every domain has a route for all of its addresses.
    addresses: Vec<String>,
    needs_login: Vec<String>,
    relay_hosts: Vec<RelayHosts>,
}

#[derive(Debug, serde::Serialize)]
struct RouteDomain {
    name: String,
    all: bool,
}

#[derive(Debug, serde::Serialize)]
struct RelayHosts {
    via: String,
    hosts: Vec<String>,
}

fn inbound_view(snap: &ConfigSnapshot) -> InboundView {
    let mut domains: BTreeMap<String, bool> = BTreeMap::new();
    let mut addresses = Vec::new();
    for route in &snap.inbound_routes {
        let value = route.domain.trim().to_lowercase();
        let single = route.match_kind == "address";
        let domain = value.rsplit('@').next().unwrap_or_default().to_string();
        *domains.entry(domain).or_default() |= !single;
        if single {
            addresses.push(value);
        }
    }
    if domains.is_empty() {
        return InboundView::default();
    }
    if domains.values().all(|all| *all) {
        addresses.clear();
    }
    let listeners = || snap.listeners.iter().filter(|l| l.enabled);
    InboundView {
        domains: domains
            .into_iter()
            .map(|(name, all)| RouteDomain { name, all })
            .collect(),
        addresses,
        needs_login: listeners()
            .filter(|l| l.require_auth)
            .map(|l| received_via(&l.bind, l.port))
            .collect(),
        relay_hosts: listeners()
            .map(|l| RelayHosts {
                via: received_via(&l.bind, l.port),
                hosts: l.relay_allowlist.clone(),
            })
            .collect(),
    }
}

/// The server of an LMTP route. Destinations are checked when saved; one that still does
/// not parse gives a name that cannot resolve, so its mail waits instead of going elsewhere.
fn lmtp_host(value: String) -> String {
    iris_core::lmtp::LmtpTarget::parse(&value)
        .map_or_else(|_| "invalid.invalid".into(), |t| t.server())
}

fn lmtp_port(value: String) -> u16 {
    iris_core::lmtp::LmtpTarget::parse(&value).map_or(24, |t| t.port)
}

/// `host[:port]` as kumod wants it: an address without a name goes in brackets.
fn smarthost(value: String) -> String {
    let value = value.trim();
    if value.parse::<IpAddr>().is_ok() {
        return format!("[{value}]");
    }
    match value.rsplit_once(':') {
        Some((ip, port)) if ip.parse::<Ipv4Addr>().is_ok() => format!("[{ip}]:{port}"),
        _ => value.to_string(),
    }
}

/// The `received_via` that kumod reports for a listener: the address that the client
/// connected to. That can be any address if the listener is bound to all of them,
/// which is `*` here.
fn received_via(bind: &str, port: i32) -> String {
    match bind.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) if ip.is_unspecified() => format!("*:{port}"),
        Ok(IpAddr::V6(ip)) => format!("[{ip}]:{port}"),
        _ => format!("{bind}:{port}"),
    }
}

/// Map iris's TLS-mode vocabulary (`opportunistic`, `require`, `disabled`, …)
/// to KumoMTA's `enable_tls` enum (`Opportunistic`, `Required`, `Disabled`, …),
/// case-insensitively. Unknown values pass through unchanged so an already-valid
/// kumod enum (or a future value) is preserved rather than silently mangled.
/// Render a string as a safely-escaped Lua single-quoted string literal, so a
/// value like an SMTP-AUTH username can never break out of the quotes or inject
/// Lua. Escapes backslash, single quote, and control characters.
fn lua_str(value: String) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\{}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

fn tls_enum(value: String) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "opportunistic" => "Opportunistic",
        "opportunistic_insecure" | "opportunisticinsecure" | "relax" => "OpportunisticInsecure",
        "require" | "required" => "Required",
        "require_insecure" | "required_insecure" | "requiredinsecure" => "RequiredInsecure",
        "disabled" | "disable" | "off" | "none" => "Disabled",
        _ => return value,
    }
    .to_string()
}

fn environment() -> Environment<'static> {
    let mut env = Environment::new();
    // `lstrip_blocks`/`trim_blocks` keep the output stable and readable.
    env.set_lstrip_blocks(true);
    env.set_trim_blocks(true);
    env.add_filter("tls_enum", tls_enum);
    env.add_filter("lua_str", lua_str);
    env.add_filter("lua_comment", lua_comment);
    env.add_filter("smarthost", smarthost);
    env.add_filter("lmtp_host", lmtp_host);
    env.add_filter("lmtp_port", lmtp_port);
    env.add_template("policy", TEMPLATE)
        .expect("policy template compiles");
    env.add_template("return_address", RETURN_ADDRESS)
        .expect("return address template compiles");
    env
}

/// Text for a `--` comment, which a line break would end.
fn lua_comment(value: String) -> String {
    value.replace(|c: char| c.is_control(), " ")
}

/// Render a snapshot into a [`RenderedPolicy`] (content + checksums + lint).
/// The snapshot is sorted first so output is deterministic.
///
/// # Errors
/// Returns an internal error only if templating itself fails (a bug).
pub fn render(snapshot: &ConfigSnapshot) -> DomainResult<RenderedPolicy> {
    render_policy(snapshot, false)
}

fn render_policy(snapshot: &ConfigSnapshot, maintenance: bool) -> DomainResult<RenderedPolicy> {
    let mut snap = snapshot.clone().sorted();
    // A disabled VMTA has no address in the policy. Its share would leave from that of the
    // machine.
    let disabled: Vec<_> = snap
        .vmtas
        .iter()
        .filter(|v| !v.enabled)
        .map(|v| v.id)
        .collect();
    for group in &mut snap.vmta_groups {
        group.members.retain(|m| !disabled.contains(&m.vmta_id));
    }
    let env = environment();
    let tmpl = env.get_template("policy").expect("template present");
    // Spec 007: per-listener allowed-From guard view. Only enabled submission
    // listeners with a non-empty (normalized) list are guarded. When this is empty no
    // guard Lua is emitted and the policy renders byte-identically to before.
    let allowed_from: Vec<AllowedFromView> = snap
        .listeners
        .iter()
        .filter(|l| l.enabled && l.kind == "submission" && !l.allowed_from_domains.is_empty())
        .map(|l| AllowedFromView {
            via: received_via(&l.bind, l.port),
            domains: l.allowed_from_domains.clone(),
        })
        .collect();
    let warmups: Vec<WarmupView> = snap
        .warmups
        .iter()
        .map(|w| WarmupView {
            id: format!("{}:{}", w.id, w.ip),
            name: w.name.clone(),
            fallback: node_limit(w.first_day, 1),
        })
        .collect();
    let rules: Vec<RoutingRule> = snap
        .routing_rules
        .iter()
        .map(|r| RoutingRule {
            name: r.label(),
            ..r.clone()
        })
        .collect();
    let content = tmpl
        .render(context! {
            allowed_from => allowed_from,
            inbound => inbound_view(&snap),
            listeners => snap.listeners,
            vmtas => snap.vmtas,
            single_vmtas => single_vmtas(&snap),
            vmta_groups => snap.vmta_groups,
            // The test of a domain in setup is named in the log like a rule.
            records_rules => !snap.global.onboarding_tests.is_empty()
                || rules.iter().any(|r| r.enabled && !r.egress_pool.is_empty()),
            // Left out of `global` when nothing is switched on.
            causes => snap.global.causes,
            // Left out of `global` when no domain is being set up.
            onboarding_tests => snap.global.onboarding_tests,
            from_domain_routing => !snap.global.onboarding_tests.is_empty()
                || rules.iter().any(|r| r.enabled && r.match_type == "sender_domain" && !r.egress_pool.is_empty()),
            routing_rules => rules,
            dkim_signers => snap.dkim_signers,
            tls_policies => snap.tls_policies,
            inbound_routes => snap.inbound_routes,
            smtp_auth_users => snap.smtp_auth_users,
            warmups => warmups,
            global => snap.global,
            maintenance => maintenance,
        })
        .map_err(|e| DomainError::internal(format!("policy render: {e}")))?;
    // Normalize a trailing newline so checksums are stable across templating tweaks.
    let content = format!("{}\n", content.trim_end());

    let (checksum, init_checksum) = checksums(&content);
    // What KumoMTA would only refuse when mail is sent blocks the Apply here.
    let addresses = snap
        .vmtas
        .iter()
        .filter(|v| v.enabled && !iris_core::vmta_address::is_single_ip(&v.ip_address))
        .map(|v| iris_core::vmta_address::problem(&v.name, &v.ip_address));
    let lint_issues = addresses.chain(lint(&content)).collect();
    Ok(RenderedPolicy {
        content,
        checksum,
        init_checksum,
        lint_issues,
    })
}

/// VMTAs that a routing rule or the default route names directly. A group with the same name comes first.
fn single_vmtas(snap: &ConfigSnapshot) -> Vec<&str> {
    let wanted = |name: &str| {
        let mut rules = snap.routing_rules.iter().filter(|r| r.enabled);
        (rules.any(|r| r.egress_pool == name) || snap.global.default_route == name)
            && !snap.vmta_groups.iter().any(|g| g.name == name)
    };
    let enabled = snap.vmtas.iter().filter(|v| v.enabled);
    enabled
        .map(|v| v.name.as_str())
        .filter(|n| wanted(n))
        .collect()
}

/// Whether two bind addresses on the same port would claim the same socket.
fn binds_overlap(a: &str, b: &str) -> bool {
    let wildcard = |s: &str| matches!(s, "" | "0.0.0.0" | "::" | "[::]");
    a == b || wildcard(a) || wildcard(b)
}

/// Render the shared snapshot **for a specific node** (spec 003, research D2/D7).
/// The node binds the all-nodes listeners plus its own, with egress node-relative:
/// an egress IP this node owns binds directly (`source_address`); an IP owned by
/// another node is emitted through that owner's SOCKS5 proxy. Produces the same
/// deterministic output as [`render`] for the resulting per-node snapshot.
///
/// # Errors
/// Returns an internal error only if templating itself fails (a bug).
pub fn render_for_node(
    snapshot: &ConfigSnapshot,
    node: &NodeIdentity,
) -> DomainResult<RenderedPolicy> {
    let mut snap = snapshot.clone();
    // Per-node listener scope (spec 008): a node binds the shared/all-nodes
    // listeners (`node_id` None) plus the ones scoped to itself. A listener
    // scoped to a different node is dropped. With no node-scoped listeners this
    // keeps the full catalog — byte-identical to the pre-feature behavior.
    let me = node.node_id.as_str();
    snap.listeners
        .retain(|l| l.node_id.is_none() || l.node_id.as_deref() == Some(me));
    // The node's own listener wins over an all-nodes one it would collide with:
    // kumod cannot bind the same socket twice, so emitting both would break it.
    let own: Vec<(String, i32)> = snap
        .listeners
        .iter()
        .filter(|l| l.enabled && l.node_id.is_some())
        .map(|l| (l.bind.clone(), l.port))
        .collect();
    snap.listeners.retain(|l| {
        l.node_id.is_some()
            || !own
                .iter()
                .any(|(bind, port)| *port == l.port && binds_overlap(bind, &l.bind))
    });
    // Node-relative egress: own IP → direct; else hop the owner's proxy.
    for v in &mut snap.vmtas {
        if node.owns_ip(&v.ip_address) {
            v.proxy_server = None;
        } else if let Some(proxy) = node.egress_owner_map.get(&v.ip_address) {
            v.proxy_server = Some(proxy.clone());
        }
        // else: leave as configured (unmapped IP / single-proxy fallback).
    }
    render_policy(&snap, node.maintenance)
}
