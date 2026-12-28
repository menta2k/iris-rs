//! Spec 021: the routes that are checked are those of the generated policy.

mod support;

use iris_core::entity::{ClusterNode, Vmta};
use iris_core::proxy_route::{RouteCheck, RouteReport, RouteState};
use iris_core::ConfigSnapshot;
use iris_policy::proxy_routes::{
    grouped, problems, routes, short_list, statuses, Level, Route, Via,
};
use iris_policy::{node_identity, peer_proxies, render_for_node};
use support::vmta;

fn node(id: &str, proxy: Option<&str>) -> ClusterNode {
    ClusterNode {
        node_id: id.into(),
        status: "active".into(),
        listeners: vec![],
        hostname: format!("{id}.example.com"),
        spool_data_path: "/data".into(),
        spool_meta_path: "/meta".into(),
        owned_egress_ips: vec![],
        proxy_endpoint: proxy.map(Into::into),
        adopted_epoch: 1,
        adopted_checksum: String::new(),
        policy_format_supported: 1,
        last_seen: chrono::Utc::now(),
        maintenance: None,
    }
}

fn owned(name: &str, ip: &str, owner: Option<&str>, proxy: Option<&str>) -> Vmta {
    Vmta {
        owner_node: owner.map(Into::into),
        proxy_server: proxy.map(Into::into),
        ..vmta(name, ip)
    }
}

/// n1 has a proxy, n2 has none.
fn cluster() -> (Vec<ClusterNode>, Vec<Vmta>) {
    let nodes = vec![node("n1", Some("10.0.0.1:5000")), node("n2", None)];
    let vmtas = vec![
        owned("a", "192.0.2.1", Some("n1"), None),
        owned("b", "192.0.2.2", Some("n2"), None),
        owned("c", "192.0.2.3", None, None),
        owned("d", "192.0.2.4", None, Some("10.0.0.9:1080")),
        owned("e", "192.0.2.5", Some("gone"), None),
        owned("f", "192.0.2.6", Some("n2"), Some("10.0.0.9:1080")),
        Vmta {
            enabled: false,
            ..owned("off", "192.0.2.7", Some("n2"), None)
        },
        // Moved to n2, but n1 still uses it itself.
        Vmta {
            enabled: false,
            ..owned("old", "192.0.2.8", Some("n1"), None)
        },
        owned("new", "192.0.2.8", Some("n2"), None),
    ];
    (nodes, vmtas)
}

fn via(me: &str) -> Vec<(String, Via)> {
    let (nodes, vmtas) = cluster();
    let found = routes(me, &nodes, &vmtas);
    found.into_iter().map(|r| (r.ip, r.via)).collect()
}

#[test]
fn every_route_is_that_of_the_policy() {
    let (nodes, vmtas) = cluster();
    for me in &nodes {
        let snapshot = ConfigSnapshot {
            vmtas: vmtas.clone(),
            node_scoped: true,
            ..Default::default()
        };
        let identity = node_identity(me, &snapshot, &peer_proxies(&nodes, &me.node_id));
        let policy = render_for_node(&snapshot, &identity).unwrap().content;
        let found = routes(&me.node_id, &nodes, &vmtas);
        assert_eq!(found.len(), 7);
        // The policy uses the proxy that a VMTA names, not that of its owner.
        let named = |r: &&Route| r.via == Via::Proxy("10.0.0.9:1080".into());
        assert!(found.iter().filter(named).all(|r| r.owner.is_none()));
        for route in found {
            // Without a proxy the policy uses an address that the node does not have.
            let (line, before) = match &route.via {
                Via::Proxy(p) => (
                    format!("socks5_proxy_source_address = '{}'", route.ip),
                    Some(format!("socks5_proxy_server = '{p}'")),
                ),
                Via::Direct | Via::Missing => (format!(" source_address = '{}'", route.ip), None),
            };
            let policy = policy.replace('"', "'");
            let at = policy
                .find(&line)
                .unwrap_or_else(|| panic!("{line}\n{policy}"));
            if let Some(server) = before {
                let previous = policy[..at].trim_end().lines().last().unwrap();
                assert!(previous.contains(&server), "{previous} is not {server}");
            }
        }
    }
}

#[test]
fn routes_depend_on_the_node() {
    let proxy = |p: &str| Via::Proxy(p.into());
    let expected = |a: Via, b: Via, f: Via| {
        let (d, e) = (proxy("10.0.0.9:1080"), Via::Missing);
        [a, b, Via::Direct, d, e, f, Via::Direct]
            .into_iter()
            .zip([1, 2, 3, 4, 5, 6, 8])
            .map(|(v, n)| (format!("192.0.2.{n}"), v))
            .collect::<Vec<_>>()
    };
    let n1 = expected(Via::Direct, Via::Missing, proxy("10.0.0.9:1080"));
    assert_eq!(via("n1"), n1);
    let n2 = expected(proxy("10.0.0.1:5000"), Via::Direct, Via::Direct);
    assert_eq!(via("n2"), n2);

    // Outside a cluster only configured proxies count.
    let (_, vmtas) = cluster();
    let alone = routes("local", &[], &vmtas);
    assert_eq!(alone.len(), 2);
    assert!(alone.iter().all(|r| r.via == proxy("10.0.0.9:1080")));
}

fn report(ip: &str, endpoint: Option<&str>, state: RouteState, fresh: bool) -> RouteReport {
    RouteReport {
        node_id: "n2".into(),
        check: RouteCheck {
            in_use: true,
            ip: ip.into(),
            owner_node: None,
            endpoint: endpoint.map(Into::into),
            state,
            detail: "reported".into(),
        },
        checked_at: chrono::Utc::now(),
        fresh,
    }
}

#[test]
fn only_what_was_reported_lately_is_known() {
    let (nodes, vmtas) = cluster();
    let level = |reports: &[RouteReport], node: &str, ip: &str| {
        let all = statuses("local", &nodes, &vmtas, reports);
        let found = all.iter().find(|s| s.node_id == node && s.ip == ip);
        let found = found.unwrap();
        (found.level, found.state)
    };
    let ip = "192.0.2.1";
    let proxy = Some("10.0.0.1:5000");
    let works = report(ip, proxy, RouteState::Works, true);
    let (unknown, ok) = (
        (Level::Unknown, RouteState::Unknown),
        (Level::Ok, RouteState::Works),
    );
    assert_eq!(level(&[], "n2", ip), unknown);
    assert_eq!(level(std::slice::from_ref(&works), "n2", ip), ok);
    let old = RouteReport {
        fresh: false,
        ..works
    };
    assert_eq!(level(&[old], "n2", ip), unknown);
    // Of the proxy from before.
    let other = report(ip, Some("10.0.0.7:5000"), RouteState::Works, true);
    assert_eq!(level(&[other], "n2", ip), unknown);
    // This needs no report.
    let missing = (Level::Failed, RouteState::NoProxy);
    assert_eq!(level(&[], "n1", "192.0.2.2"), missing);
    let own = report("192.0.2.2", None, RouteState::AddressMissing, true);
    let warning = (Level::Warning, RouteState::AddressMissing);
    assert_eq!(level(&[own], "n2", "192.0.2.2"), warning);
}

#[test]
fn problems_are_told_once() {
    let nodes = vec![node("n1", None), node("n2", None)];
    let vmtas: Vec<_> = (1..=7)
        .map(|n| owned(&format!("v{n}"), &format!("192.0.2.{n}"), Some("n1"), None))
        .collect();
    let all = statuses("local", &nodes, &vmtas, &[]);
    assert_eq!((all.len(), grouped(&all).len()), (14, 2));
    let told = problems(&all);
    assert_eq!(told.len(), 1, "own addresses are unknown, not a problem");
    assert_eq!(
        told[0],
        "n2 cannot send from 192.0.2.1, 192.0.2.2, 192.0.2.3, 192.0.2.4, 192.0.2.5 and 2 more: \
         n1 has no proxy endpoint. Run `sudo iris proxy install` on n1, or choose another owner \
         node for these VMTAs."
    );
    assert_eq!(short_list(&["a", "b"]), "a, b");
    let gone = [owned("x", "192.0.2.9", Some("n9"), None)];
    let told = problems(&statuses("local", &nodes, &gone, &[]));
    assert!(
        told[0].contains("n9 is not a node of this cluster"),
        "{told:?}"
    );
}
