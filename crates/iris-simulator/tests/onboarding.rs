//! Spec 038: mail is routed by the domain of its From address, and a test message of a
//! domain that is being set up goes through its group before its rule is on.

#[allow(dead_code)]
mod support;

use iris_core::entity::RoutingRule;
use iris_core::simulation::{Header, SimulatedMessage};
use iris_core::snapshot::{OnboardingRoute, ResolvedGlobalSettings, CURRENT_POLICY_FORMAT};
use iris_core::ConfigSnapshot;
use iris_simulator::{simulate, Facts, Simulation};
use support::snapshot;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

fn from_rule(enabled: bool) -> RoutingRule {
    RoutingRule {
        name: "From new.example".into(),
        priority: 1,
        match_type: "sender_domain".into(),
        match_header: None,
        match_conditions: serde_json::json!({}),
        match_sender_domain: Some("New.Example".into()),
        enabled,
        ..snapshot().routing_rules[0].clone()
    }
}

fn message(from: &str, token: Option<&str>) -> SimulatedMessage {
    let mut headers = vec![Header {
        name: "From".into(),
        value: format!("Sender <{from}>"),
    }];
    if let Some(token) = token {
        headers.push(Header {
            name: "X-Iris-Onboarding".into(),
            value: token.into(),
        });
    }
    SimulatedMessage {
        sender: from.into(),
        recipient: "someone@example.org".into(),
        headers,
        client_ip: Some("10.1.2.3".parse().unwrap()),
        ..Default::default()
    }
}

fn run(snapshot: &ConfigSnapshot, message: &SimulatedMessage) -> Simulation {
    let rendered = iris_policy::render(snapshot).unwrap();
    assert!(rendered.is_valid(), "{:?}", rendered.lint_issues);
    simulate(&rendered.content, message, &Facts::default()).unwrap()
}

fn being_set_up() -> ConfigSnapshot {
    ConfigSnapshot {
        routing_rules: vec![from_rule(false)],
        global: ResolvedGlobalSettings {
            onboarding_tests: vec![OnboardingRoute {
                token_hash: TOKEN.into(),
                pool: "bulk".into(),
                domain: "new.example".into(),
            }],
            ..Default::default()
        },
        ..snapshot()
    }
}

#[test]
fn mail_is_routed_by_the_domain_of_its_from_address() {
    let s = ConfigSnapshot {
        routing_rules: vec![from_rule(true)],
        ..snapshot()
    };
    assert_eq!(s.needed_format(), 6);
    let own = run(&s, &message("News@NEW.example", None));
    assert_eq!(own.pool.as_deref(), Some("bulk"), "{own:#?}");
    for other in [
        "news@other.example",
        "news@sub.new.example",
        "news@new.example.org",
    ] {
        assert_eq!(run(&s, &message(other, None)).pool, None, "{other}");
    }
}

#[test]
fn a_rule_that_is_off_routes_nothing() {
    let s = ConfigSnapshot {
        routing_rules: vec![from_rule(false)],
        ..snapshot()
    };
    assert_eq!(run(&s, &message("news@new.example", None)).pool, None);
    assert!(s.needed_format() < 6);
}

#[test]
fn only_a_test_with_the_token_and_the_domain_takes_the_group() {
    let s = being_set_up();
    assert_eq!(s.needed_format(), 6);
    let test = run(&s, &message("onboarding-1@new.example", Some(TOKEN)));
    assert_eq!(test.pool.as_deref(), Some("bulk"), "{test:#?}");
    // Real mail of the domain waits for the activation.
    assert_eq!(run(&s, &message("news@new.example", None)).pool, None);
    // A wrong token, or the right one for another domain, chooses nothing.
    let wrong = "ffffffffffffffffffffffffffffffff";
    assert_eq!(run(&s, &message("a@new.example", Some(wrong))).pool, None);
    assert_eq!(run(&s, &message("a@other.example", Some(TOKEN))).pool, None);
}

#[test]
fn the_token_header_does_not_leave_with_the_message() {
    let policy = iris_policy::render(&being_set_up()).unwrap().content;
    assert!(policy.contains("msg:remove_all_named_headers('X-Iris-Onboarding')"));
}

#[test]
fn without_either_the_policy_is_as_before() {
    let plain = iris_policy::render(&snapshot()).unwrap();
    for added in ["iris_from_domain", "X-Iris-Onboarding", "Setup test"] {
        assert!(!plain.content.contains(added), "{added}");
    }
    let off = ConfigSnapshot {
        routing_rules: vec![snapshot().routing_rules[0].clone(), from_rule(false)],
        ..snapshot()
    };
    assert_eq!(iris_policy::render(&off).unwrap().content, plain.content);
    // And nothing new is in the stored form of a configuration without them.
    let json = serde_json::to_string(&snapshot()).unwrap();
    assert!(!json.contains("onboarding_tests") && !json.contains("match_sender_domain"));
    const { assert!(CURRENT_POLICY_FORMAT >= 6) };
}

#[test]
fn a_domain_with_a_quote_cannot_leave_its_string() {
    let mut s = being_set_up();
    s.global.onboarding_tests[0].domain = "x'] os.exit() --".into();
    s.global.onboarding_tests[0].token_hash = "t' or true --".into();
    let rendered = iris_policy::render(&s).unwrap();
    assert!(rendered.is_valid(), "{:?}", rendered.lint_issues);
    assert_eq!(run(&s, &message("a@new.example", Some("zzz"))).pool, None);
}

#[test]
fn the_test_passes_a_list_of_senders_that_does_not_have_the_domain_yet() {
    let mut s = being_set_up();
    s.smtp_auth_users = vec!["app".into()];
    s.listeners[0].allowed_from_domains = vec!["old.example".into()];
    let logged_in = |token| SimulatedMessage {
        login: Some("app".into()),
        ..message("news@new.example", token)
    };
    // The domain is put on the list only when it is activated.
    let test = run(&s, &logged_in(Some(TOKEN)));
    assert_eq!(test.pool.as_deref(), Some("bulk"), "{:?}", test.text);
    let other = run(&s, &logged_in(None));
    assert_eq!(
        other.text.as_deref(),
        Some("5.7.1 sender domain not permitted")
    );
    let wrong = run(&s, &logged_in(Some("wrong")));
    assert_eq!(
        wrong.text.as_deref(),
        Some("5.7.1 sender domain not permitted")
    );
    // Nothing in what the simulator tells names the hash.
    assert!(!format!("{test:?}").contains(TOKEN), "{test:?}");
}
