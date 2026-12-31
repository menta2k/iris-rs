//! Spec 042: an inbound route that delivers to a mailbox server over LMTP.

use iris_core::snapshot::{
    InboundRouteEntry, ResolvedGlobalSettings, ShapingSettings, CURRENT_POLICY_FORMAT,
};
use iris_core::ConfigSnapshot;
use iris_policy::render;

fn route(domain: &str, kind: &str, destination: &str) -> InboundRouteEntry {
    InboundRouteEntry {
        domain: domain.into(),
        kind: kind.into(),
        destination: destination.into(),
        spam_scan: "off".into(),
        webhook_sign: false,
        match_kind: "domain".into(),
    }
}

fn snapshot(routes: Vec<InboundRouteEntry>) -> ConfigSnapshot {
    ConfigSnapshot {
        inbound_routes: routes,
        ..Default::default()
    }
    .sorted()
}

fn lmtp() -> ConfigSnapshot {
    snapshot(vec![route("example.test", "lmtp", "mail.internal:24")])
}

#[test]
fn the_route_has_its_queue_and_speaks_lmtp_in_plain() {
    let r = render(&lmtp()).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    let c = &r.content;
    assert!(c.contains("msg:set_meta('iris_route_kind', 'lmtp')"), "{c}");
    assert!(c.contains("msg:set_meta('queue', 'iris_route_0')"), "{c}");
    assert!(
        c.contains("protocol = { smtp = { mx_list = { 'mail.internal' } } },"),
        "{c}"
    );
    assert!(
        c.contains(
            "return kumo.make_egress_path { use_lmtp = true, smtp_port = 24, enable_tls = 'Disabled' }"
        ),
        "{c}"
    );
}

#[test]
fn it_is_sent_from_the_node_itself() {
    let c = render(&lmtp()).unwrap().content;
    let queue = c.split("mx_list = { 'mail.internal' }").nth(1).unwrap();
    let queue = queue.split("\n  end").next().unwrap();
    assert!(!queue.contains("egress_pool"), "{queue}");
}

#[test]
fn the_path_of_another_queue_is_not_touched() {
    let c = render(&lmtp()).unwrap().content;
    let path = c.split("kumo.on('get_egress_path_config'").nth(1).unwrap();
    let first = path.find("if domain == 'iris_route_0' then").unwrap();
    assert!(first < path.find("make_egress_path { enable_tls").unwrap());
    assert_eq!(c.matches("use_lmtp").count(), 1);
}

#[test]
fn each_route_keeps_the_number_of_its_queue() {
    let snap = snapshot(vec![
        route("a.test", "forward", "relay.internal:25"),
        route("b.test", "lmtp", "10.0.0.5:2424"),
        route("c.test", "lmtp", "[fd00::5]:24"),
    ]);
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    let c = &r.content;
    for (queue, server, port) in [(1, "10.0.0.5", 2424), (2, "[fd00::5]", 24)] {
        let config = format!(
            "if domain == 'iris_route_{queue}' then\n    return kumo.make_queue_config {{\n      protocol = {{ smtp = {{ mx_list = {{ '{server}' }} }} }},\n      -- An own server that is down or a full mailbox is tried again soon.\n      retry_interval = '60s',"
        );
        assert!(c.contains(&config), "{config}\n{c}");
        let path = format!(
            "if domain == 'iris_route_{queue}' then\n    return kumo.make_egress_path {{ use_lmtp = true, smtp_port = {port},"
        );
        assert!(c.contains(&path), "{path}\n{c}");
    }
    assert!(!c.contains("iris_route_0' then\n    return kumo.make_egress_path"));
}

#[test]
fn traffic_shaping_keeps_its_paths_for_everything_else() {
    let mut snap = lmtp();
    snap.global = ResolvedGlobalSettings {
        shaping: ShapingSettings {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    let c = &r.content;
    assert!(c.contains("use_lmtp = true"), "{c}");
    assert!(
        c.contains("return iris_shaper.get_egress_path_config(domain, egress_source, site_name)"),
        "{c}"
    );
    assert_eq!(c.matches("kumo.on('get_egress_path_config'").count(), 1);
}

#[test]
fn the_retry_time_of_the_installation_applies() {
    let mut snap = lmtp();
    snap.global.max_retry_secs = Some(7200);
    let c = render(&snap).unwrap().content;
    let queue = c.split("mx_list = { 'mail.internal' }").nth(1).unwrap();
    assert!(queue
        .split("\n  end")
        .next()
        .unwrap()
        .contains("max_age = '7200s'"));
}

#[test]
fn without_an_lmtp_route_nothing_changes() {
    let other = snapshot(vec![route("a.test", "forward", "relay.internal:25")]);
    for snap in [ConfigSnapshot::default(), other] {
        let c = render(&snap).unwrap().content;
        assert!(!c.contains("lmtp"), "{c}");
        assert!(snap.needed_format() < CURRENT_POLICY_FORMAT);
    }
    let mut shaped = ConfigSnapshot::default();
    shaped.global.shaping.enabled = true;
    let c = render(&shaped).unwrap().content;
    assert!(c.contains("kumo.on('get_egress_path_config', iris_shaper.get_egress_path_config)"));
}

#[test]
fn an_lmtp_route_needs_the_newest_format() {
    assert_eq!(lmtp().needed_format(), CURRENT_POLICY_FORMAT);
}

#[test]
fn a_destination_that_is_not_a_host_cannot_reach_the_policy_as_code() {
    let snap = snapshot(vec![route(
        "example.test",
        "lmtp",
        "x' } } } os.exit() --:24",
    )]);
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(r.content.contains("mx_list = { 'invalid.invalid' }"));
    assert!(!r.content.contains("os.exit() --:24' } }"));
}
