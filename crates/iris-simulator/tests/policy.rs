//! What policies of the real renderer do with messages.

use iris_core::entity::RoutingRule;
use iris_core::simulation::{Decision, Header, SimulatedMessage, SpamResult};
use iris_core::snapshot::{
    BounceDomainMapping, DkimSigner, InboundRouteEntry, ShapingSettings, TlsPolicyEntry,
    VerpSettings, WarmupSource,
};
use iris_core::ConfigSnapshot;
use iris_simulator::{simulate, Facts};
use uuid::Uuid;

mod support;
use support::*;

#[test]
fn a_rule_chooses_the_group_and_says_why() {
    let s = run(&snapshot(), &with_header("X-Mail-Class", "bulk"));
    assert_eq!(s.decision, Decision::Accepted, "{s:#?}");
    assert_eq!(s.queue.as_deref(), Some("bulk@example.org"));
    assert_eq!(s.pool.as_deref(), Some("bulk"));
    let shares: Vec<_> = s
        .sources
        .iter()
        .map(|x| (x.name.as_str(), x.share))
        .collect();
    assert_eq!(shares, [("a", 0.25), ("b", 0.75)]);
    assert_eq!(s.sources[0].ip.as_deref(), Some("192.0.2.1"));
    assert_eq!(s.sources[0].ehlo.as_deref(), Some("a.example.com"));
    assert_eq!(s.sources[0].tls.as_deref(), Some("Opportunistic"));
    assert!(
        told(
            &s,
            "group bulk, because the header X-Mail-Class is \"bulk\""
        ),
        "{s:#?}"
    );

    let other = run(&snapshot(), &message());
    assert_eq!(
        (other.pool, other.queue.as_deref()),
        (None, Some("example.org"))
    );
}

/// Two rules, of which the second one applies.
fn two_rules() -> ConfigSnapshot {
    let second = snapshot().routing_rules[0].clone();
    let first = RoutingRule {
        name: String::new(),
        priority: second.priority - 1,
        match_conditions: serde_json::json!({ "equals": "other" }),
        egress_pool: "other".into(),
        ..second.clone()
    };
    ConfigSnapshot {
        routing_rules: vec![first, second],
        ..snapshot()
    }
}

#[test]
fn the_rule_that_applies_is_named_not_the_first_one() {
    let bulk = with_header("X-Mail-Class", "bulk");
    let policy = iris_policy::render(&two_rules()).unwrap().content;
    // Earlier versions wrote all rules in one line.
    let one_line = policy.replace("end ;\n", "end ;");
    assert_ne!(policy, one_line);
    for policy in [&policy, &one_line] {
        let s = simulate(policy, &bulk, &Facts::default()).unwrap();
        let why = "group bulk, because the header X-Mail-Class is \"bulk\"";
        assert!(told(&s, why), "{s:#?}");
    }
}

#[test]
fn forwarded_mail_uses_the_group_of_its_rule() {
    let s = ConfigSnapshot {
        inbound_routes: vec![route(
            "fwd.example",
            "domain",
            "forward",
            "relay.example:26",
        )],
        ..snapshot()
    };
    let to = |m: SimulatedMessage| SimulatedMessage {
        recipient: "x@fwd.example".into(),
        ..m
    };
    let bulk = run(&s, &to(with_header("X-Mail-Class", "bulk")));
    assert_eq!(
        bulk.queue.as_deref(),
        Some("bulk@iris_route_0"),
        "{bulk:#?}"
    );
    assert_eq!(bulk.pool.as_deref(), Some("bulk"));
    assert!(told(&bulk, "relay.example:26"), "{bulk:#?}");
    let other = run(&s, &to(message()));
    assert_eq!(other.queue.as_deref(), Some("iris_route_0"));
    assert_eq!(other.pool, None);
}

#[test]
fn every_kind_of_rule_matches() {
    let rule = |kind: &str, recipient: Option<&str>, ip: Option<&str>| RoutingRule {
        name: String::new(),
        match_type: kind.into(),
        match_recipient: recipient.map(Into::into),
        match_sender_ip: ip.map(Into::into),
        match_sender_domain: None,
        match_header: None,
        ..snapshot().routing_rules[0].clone()
    };
    for (rule, why) in [
        (
            rule("recipient_email", Some("Joe@Example.org"), None),
            "recipient is joe@example.org",
        ),
        (
            rule("recipient_domain", Some("example.org"), None),
            "domain of the recipient is example.org",
        ),
        (
            rule("sender_ip", None, Some("10.0.0.5")),
            "address 10.0.0.5",
        ),
    ] {
        let s = ConfigSnapshot {
            routing_rules: vec![rule],
            ..snapshot()
        };
        let m = SimulatedMessage {
            client_ip: Some("10.0.0.5".parse().unwrap()),
            recipient: "JOE@example.org".into(),
            ..message()
        };
        let got = run(&s, &m);
        assert_eq!(got.pool.as_deref(), Some("bulk"), "{got:#?}");
        assert!(told(&got, why), "{got:#?}");
    }
}

#[test]
fn suppressed_recipients_are_refused() {
    let s = with_redis();
    let facts = |suppressed| Facts {
        suppressed,
        ..Default::default()
    };
    let upper = SimulatedMessage {
        recipient: "JOE@example.org".into(),
        ..message()
    };
    let got = simulated(&s, &upper, &facts(Some(true)));
    assert_eq!((got.decision, got.code), (Decision::Refused, Some(550)));
    assert_eq!(got.text.as_deref(), Some("5.7.1 recipient is suppressed"));
    assert_eq!(got.queue, None);
    assert_eq!(
        simulated(&s, &upper, &facts(Some(false))).decision,
        Decision::Accepted
    );
    let unseen = simulated(&s, &upper, &facts(None));
    assert_eq!(unseen.decision, Decision::Accepted);
    assert!(told(&unseen, "was not checked"));
}

/// Spec 037: with policies of causes the policy asks more, and the simulator knows it.
#[test]
fn the_parts_of_cause_policies_are_simulated() {
    let mut s = with_redis();
    s.global.causes = iris_core::snapshot::CauseSwitches {
        count_attempts: true,
        end_waiting: true,
        refuse_missing_domains: true,
    };
    s.global.max_retry_secs = Some(172_800);
    let facts = |suppressed| Facts {
        suppressed,
        ..Default::default()
    };
    let got = simulated(&s, &message(), &facts(Some(false)));
    assert_eq!(got.decision, Decision::Accepted, "{:?}", got.steps);
    assert!(got.unknown.is_empty(), "{:?}", got.unknown);
    assert!(told(&got, "The recipient is not suppressed."));
    let asked = |text: &str| got.steps.iter().filter(|s| s.text.contains(text)).count();
    assert_eq!(
        asked("suppressed"),
        1,
        "the domain is not a second question"
    );
    assert!(told(&got, "takes the domain to exist"));
    // An address or its whole domain: Iris says which, the policy refuses alike.
    let refused = simulated(&s, &message(), &facts(Some(true)));
    assert_eq!(
        (refused.decision, refused.code),
        (Decision::Refused, Some(550))
    );
}

#[test]
fn relaying_needs_a_trusted_client_or_a_login() {
    let outside = SimulatedMessage {
        client_ip: Some("198.51.100.7".parse().unwrap()),
        ..message()
    };
    let got = run(&snapshot(), &outside);
    assert_eq!((got.decision, got.code), (Decision::Refused, Some(550)));
    assert!(got
        .text
        .unwrap()
        .starts_with("5.7.1 relaying not permitted"));

    let mut s = snapshot();
    s.smtp_auth_users = vec!["app".into()];
    s.listeners[0].require_auth = true;
    let login = |user: &str| SimulatedMessage {
        login: Some(user.into()),
        ..outside.clone()
    };
    assert_eq!(run(&s, &login("app")).decision, Decision::Accepted);
    let wrong = run(&s, &login("nobody"));
    assert_eq!((wrong.decision, wrong.code), (Decision::Refused, Some(535)));
}

#[test]
fn a_listener_can_limit_the_senders() {
    let mut s = snapshot();
    s.smtp_auth_users = vec!["app".into()];
    s.listeners[0].allowed_from_domains = vec!["cars.example".into()];
    let from = |domain: &str| SimulatedMessage {
        login: Some("app".into()),
        ..with_header("From", &format!("Cars <news@{domain}>"))
    };
    assert_eq!(run(&s, &from("Cars.example")).decision, Decision::Accepted);
    let got = run(&s, &from("cras.example"));
    assert_eq!(
        got.text.as_deref(),
        Some("5.7.1 sender domain not permitted")
    );
}

#[test]
fn inbound_routes_are_shown() {
    let outside = |to: &str| SimulatedMessage {
        client_ip: Some("198.51.100.7".parse().unwrap()),
        recipient: to.into(),
        ..message()
    };
    let s = ConfigSnapshot {
        inbound_routes: vec![
            route("box@addr.example", "address", "maildir", "/mail/box"),
            route("fwd.example", "domain", "forward", "relay.example:26"),
            route(
                "hook.example",
                "domain",
                "webhook",
                "https://hook.example/in",
            ),
        ],
        ..snapshot()
    };
    for (to, kind, destination) in [
        ("Box@addr.example", "maildir", "/mail/box"),
        ("x@fwd.example", "forward", "relay.example:26"),
        ("x@hook.example", "webhook", "https://hook.example/in"),
    ] {
        let got = run(&s, &outside(to));
        assert_eq!(got.decision, Decision::Accepted, "{got:#?}");
        assert_eq!(got.route.as_deref(), Some(kind));
        assert_eq!(got.destination.as_deref(), Some(destination));
        assert!(got.queue.unwrap().starts_with("iris_route_"));
        assert!(got.sources.is_empty());
    }
    let got = run(&s, &outside("other@addr.example"));
    assert_eq!(got.text.as_deref(), Some("5.1.1 there is no such mailbox"));
}

#[test]
fn the_answer_of_the_scanner_is_assumed() {
    let mut s = snapshot();
    s.global.rspamd_url = "http://user:secret@scanner".into();
    s.global.scan_enrichment.add_headers = true;
    s.inbound_routes = vec![InboundRouteEntry {
        spam_scan: "enforce".into(),
        ..route("in.example", "domain", "maildir", "/mail")
    }];
    let m = |spam_result| SimulatedMessage {
        recipient: "x@in.example".into(),
        spam_result,
        ..message()
    };
    let spam = run(&s, &m(SpamResult::Spam));
    assert_eq!(spam.text.as_deref(), Some("5.7.1 rejected by spam policy"));
    let marked = run(&s, &m(SpamResult::Suspicious));
    assert_eq!(marked.decision, Decision::Accepted, "{marked:#?}");
    assert!(marked
        .headers_added
        .iter()
        .any(|h| h.name == "X-Spam" && h.value == "Yes"));
    let text = serde_json::to_string(&[spam, marked]).unwrap();
    assert!(!text.contains("secret"), "{text}");
}

#[test]
fn bounces_come_back_and_senders_are_replaced() {
    let mut s = with_redis();
    s.global.verp = VerpSettings {
        enabled: true,
        default_bounce_domain: "bounce.example.com".into(),
        ..Default::default()
    };
    let got = run(&s, &message());
    let after = got.sender_after.unwrap();
    assert!(after.starts_with("b+0000000000000000.") && after.ends_with("@bounce.example.com"));
    let bounce = SimulatedMessage {
        sender: String::new(),
        recipient: "b+x@bounce.example.com".into(),
        client_ip: Some("198.51.100.7".parse().unwrap()),
        ..message()
    };
    let got = run(&s, &bounce);
    assert_eq!(got.queue.as_deref(), Some("iris_dsn_catcher"), "{got:#?}");
    assert_eq!(got.route.as_deref(), Some("bounce"));
}

/// Spec 026: as with DKIM, a subdomain uses the nearest parent.
#[test]
fn the_return_address_belongs_to_the_from_domain() {
    let mut s = with_redis();
    s.global.verp = VerpSettings {
        enabled: true,
        domain_map: vec![BounceDomainMapping {
            from_domain: "cars.test".into(),
            bounce_domain: "bounce.cars.test".into(),
        }],
        key_path: "/keys/k.key".into(),
        ..Default::default()
    };
    let after = |from: &str, sender: &str| {
        let mut m = SimulatedMessage {
            sender: sender.into(),
            ..message()
        };
        m.headers.retain(|h| !h.name.eq_ignore_ascii_case("From"));
        m.headers.push(Header {
            name: "From".into(),
            value: from.into(),
        });
        let got = run(&s, &m);
        assert_eq!(got.decision, Decision::Accepted, "{got:#?}");
        got.sender_after
    };
    for from in ["no-reply@cars.test", "A <a@news.CARS.test>"] {
        let after = after(from, "x@app.test").unwrap();
        assert!(after.ends_with("@bounce.cars.test"), "{after}");
    }
    assert_eq!(after("a@other.test", "x@app.test"), None);
    assert_eq!(after("a@notcars.test", "x@app.test"), None);
    assert_eq!(
        after("no-reply@cars.test", ""),
        None,
        "a bounce has no sender"
    );
}

/// Spec 027.
#[test]
fn mail_without_a_matching_rule_uses_the_default_route() {
    let mut s = with_redis();
    let mut m = message();
    m.headers
        .retain(|h| !h.name.eq_ignore_ascii_case("X-Mail-Class"));
    for (route, sources) in [("b", 1), ("bulk", 2)] {
        s.global.default_route = route.into();
        let got = run(&s, &m);
        assert_eq!(got.pool.as_deref(), Some(route), "{got:#?}");
        assert_eq!(got.sources.len(), sources);
        assert!(format!("{got:?}").contains("the default route"), "{got:#?}");
    }
    // A pinned group keeps each message with one address.
    s.global.pinned_pools = vec!["bulk".into()];
    let got = run(&s, &m);
    assert_eq!(got.pool.as_deref(), Some("bulk"), "{got:#?}");
    assert!(
        format!("{got:?}").contains("the default route, bulk."),
        "{got:#?}"
    );
    assert!(got.queue.unwrap().contains("bulk-pin-"));

    // A rule that matches comes first.
    s.global.default_route = "b".into();
    let got = run(&s, &with_header("X-Mail-Class", "bulk"));
    assert_eq!(got.pool.as_deref(), Some("bulk"));
    assert!(!format!("{got:?}").contains("the default route"));
}

#[test]
fn a_pinned_group_shows_all_of_its_shares() {
    let mut s = snapshot();
    s.global.pinned_pools = vec!["bulk".into()];
    let got = run(&s, &with_header("X-Mail-Class", "bulk"));
    assert!(got.queue.as_ref().unwrap().starts_with("bulk-pin-"));
    assert_eq!(got.pool.as_deref(), Some("bulk"));
    assert_eq!(got.sources.len(), 2);
    assert!(told(&got, "Each message stays with one sending address"));
}

#[test]
fn encryption_signatures_and_limits_are_shown() {
    let mut s = with_redis();
    s.tls_policies = vec![TlsPolicyEntry {
        domain: "example.org".into(),
        mode: "require".into(),
    }];
    s.dkim_signers = vec![DkimSigner {
        domain: "example.com".into(),
        selector: "s1".into(),
        key_path: "/keys/s1".into(),
    }];
    let id = s.vmtas[0].id;
    s.warmups = vec![WarmupSource {
        id,
        name: "a".into(),
        ip: "192.0.2.1".into(),
        first_day: 50,
    }];
    let mut m = with_header("X-Mail-Class", "bulk");
    m.headers
        .extend(with_header("From", "a@example.com").headers);
    let got = run(&s, &m);
    assert!(
        got.sources
            .iter()
            .all(|x| x.tls.as_deref() == Some("Required")),
        "{got:#?}"
    );
    assert_eq!(got.signatures[0].selector, "s1");
    // It is completed, although the policy still has it.
    assert!(got.sources[0].limits.is_empty(), "{got:#?}");
    let facts = Facts {
        warmups: [(format!("{id}:192.0.2.1"), "200/day,max_burst=8".to_string())].into(),
        ..Default::default()
    };
    let got = simulated(&s, &m, &facts);
    assert_eq!(got.sources[0].limits, ["warm-up 200/day,max_burst=8"]);
    assert!(!serde_json::to_string(&got).unwrap().contains("/keys/"));
}

/// Every message once got a signature of every domain.
#[test]
fn only_the_from_domain_signs() {
    let mut s = snapshot();
    let signer = |domain: &str, selector: &str| DkimSigner {
        domain: domain.into(),
        selector: selector.into(),
        key_path: format!("/keys/{domain}"),
    };
    s.dkim_signers = vec![
        signer("cars.test", "s1"),
        signer("jobs.test", "s1"),
        signer("news.cars.test", "s2"),
    ];
    let signed_by = |from: &str| -> Vec<String> {
        let got = run(&s, &with_header("From", from));
        assert_eq!(got.decision, Decision::Accepted, "{from}: {got:#?}");
        got.signatures.into_iter().map(|x| x.domain).collect()
    };
    assert_eq!(signed_by("Cars <a@CARS.test>"), ["cars.test"]);
    assert_eq!(signed_by("a@news.cars.test"), ["news.cars.test"]);
    assert_eq!(signed_by("a@x.shop.cars.test"), ["cars.test"], "the parent");
    assert!(signed_by("a@notcars.test").is_empty());
    assert!(signed_by("a@other.test").is_empty());
    assert!(
        signed_by("a@cars.test, b@jobs.test").is_empty(),
        "not one address"
    );
}

/// The variable that is used at start once was declared after it.
#[test]
fn shaping_is_not_simulated_and_this_is_said() {
    let mut s = snapshot();
    s.global.shaping = ShapingSettings {
        enabled: true,
        tsa_url: "http://127.0.0.1:8008".into(),
        ..Default::default()
    };
    for m in [with_header("X-Mail-Class", "bulk"), message()] {
        let got = run(&s, &m);
        assert_eq!(got.decision, Decision::Accepted, "{got:#?}");
        assert!(told(&got, "It is not simulated"));
    }
}

#[test]
fn a_node_in_maintenance_refuses() {
    let node = iris_core::NodeIdentity {
        node_id: "n1".into(),
        maintenance: true,
        ..Default::default()
    };
    let policy = iris_policy::render_for_node(&snapshot(), &node).unwrap();
    let got = simulate(&policy.content, &message(), &Facts::default()).unwrap();
    assert_eq!((got.decision, got.code), (Decision::Refused, Some(421)));
}

#[test]
fn a_group_without_addresses_and_a_missing_listener_are_told() {
    let mut s = snapshot();
    s.vmta_groups[0].enabled = false;
    let m = with_header("X-Mail-Class", "bulk");
    assert!(told(&run(&s, &m), "the mail would wait"));
    let elsewhere = SimulatedMessage {
        listener: Some("0.0.0.0:26".into()),
        ..m
    };
    let got = run(&s, &elsewhere);
    assert_eq!(got.decision, Decision::Unknown);
    assert!(told(&got, "has no listener 0.0.0.0:26"));
}

#[test]
fn differences_are_named() {
    let m = with_header("X-Mail-Class", "bulk");
    let mut s = snapshot();
    let before = run(&s, &m);
    s.vmta_groups[0].name = "other".into();
    s.routing_rules[0].egress_pool = "other".into();
    assert_eq!(before.differences(&run(&s, &m)), ["queue", "pool"]);
    assert!(before.differences(&before).is_empty());
}

#[test]
fn a_run_is_fast() {
    let mut s = snapshot();
    let rule = s.routing_rules[0].clone();
    s.routing_rules = (0..2000)
        .map(|n| RoutingRule {
            name: String::new(),
            id: Uuid::new_v4(),
            match_conditions: serde_json::json!({ "equals": format!("c{n}") }),
            ..rule.clone()
        })
        .collect();
    let policy = iris_policy::render(&s).unwrap().content;
    let start = std::time::Instant::now();
    let got = simulate(
        &policy,
        &with_header("X-Mail-Class", "c1999"),
        &Facts::default(),
    )
    .unwrap();
    assert_eq!(got.pool.as_deref(), Some("bulk"), "{got:#?}");
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
}

/// Spec 036: the switch that adds a Message-ID must not stop the simulation.
#[test]
fn a_missing_message_id_is_added_and_the_run_goes_on() {
    let mut s = snapshot();
    s.global.add_message_id = true;
    let without = run(&s, &message());
    assert_eq!(without.decision, Decision::Accepted, "{without:#?}");
    assert!(without.unknown.is_empty(), "{without:#?}");
    assert!(without.headers_added.iter().any(|h| h.name == "Message-ID"));
    assert!(told(&without, "no Message-ID"), "{without:#?}");

    let with = run(&s, &with_header("Message-ID", "<1@example.org>"));
    assert_eq!(with.decision, Decision::Accepted, "{with:#?}");
    assert!(!with.headers_added.iter().any(|h| h.name == "Message-ID"));
    assert_eq!(with.queue, without.queue);
}
