//! Spec 037 — what the policies of causes add to the generated policy: failed attempts
//! reach Iris, waiting mail of a suppressed recipient ends, mail for a domain that does
//! not exist is refused, and mail is retried only so long. Each only when wanted.

use iris_core::snapshot::{
    CauseSwitches, ConfigSnapshot, LogTransport, ResolvedGlobalSettings, CURRENT_POLICY_FORMAT,
};
use iris_policy::render;

const REDIS: &str = "redis://127.0.0.1:6379/0";

fn global(causes: CauseSwitches, redis: bool) -> ResolvedGlobalSettings {
    ResolvedGlobalSettings {
        suppression_redis_url: REDIS.into(),
        log_transport: if redis {
            LogTransport::RedisStream {
                stream: "iris.mail.events".into(),
            }
        } else {
            LogTransport::Http
        },
        log_hook_url: "http://127.0.0.1:8080/api/v1/ingest/logs".into(),
        causes,
        ..Default::default()
    }
}

fn policy(global: ResolvedGlobalSettings) -> iris_core::RenderedPolicy {
    let snapshot = ConfigSnapshot {
        global,
        ..Default::default()
    };
    let rendered = render(&snapshot).unwrap();
    assert!(rendered.is_valid(), "{:?}", rendered.lint_issues);
    rendered
}

const ALL: CauseSwitches = CauseSwitches {
    count_attempts: true,
    end_waiting: true,
    refuse_missing_domains: true,
};

#[test]
fn nothing_is_added_unless_wanted() {
    for redis in [true, false] {
        let off = policy(global(CauseSwitches::default(), redis)).content;
        for added in [
            "requeue_message",
            "lookup_mx",
            "iris: domain",
            "iris: recipient is suppressed",
            "max_age",
            "'@' ..",
        ] {
            assert!(!off.contains(added), "{added}");
        }
        assert!(off.contains("if t == 'Reception' or t == 'TransientFailure' then"));
    }
    let json = serde_json::to_string(&ResolvedGlobalSettings::default()).unwrap();
    assert!(!json.contains("causes"), "changes revisions");
    assert!(!json.contains("max_retry_secs"), "changes revisions");
    assert_eq!(ConfigSnapshot::default().needed_format(), 1);
}

#[test]
fn failed_attempts_reach_iris_without_recording_everything() {
    for redis in [true, false] {
        let counting = CauseSwitches {
            count_attempts: true,
            ..Default::default()
        };
        let (off, on) = (
            policy(global(CauseSwitches::default(), redis)),
            policy(global(counting, redis)),
        );
        assert!(
            on.content.contains("if t == 'Reception' then"),
            "arrivals still stay out"
        );
        assert!(!on.content.contains("'TransientFailure' then"));
        assert_eq!(off.init_checksum, on.init_checksum, "a reload is enough");
        // Recording everything already ships them.
        let recording = ResolvedGlobalSettings {
            record_message_events: true,
            ..global(counting, redis)
        };
        assert!(!policy(recording).content.contains("if t == 'Reception'"));
    }
}

#[test]
fn waiting_mail_of_a_suppressed_recipient_is_ended() {
    let ending = CauseSwitches {
        count_attempts: true,
        end_waiting: true,
        ..Default::default()
    };
    let on = policy(global(ending, true)).content;
    let hook = on.find("kumo.on('requeue_message'").expect("the hook");
    let body = &on[hook..hook + on[hook..].find("\nend)").unwrap()];
    assert!(
        body.contains("kumo.reject(550, '5.1.1 iris: recipient is suppressed')"),
        "{body}"
    );
    assert!(body.contains("iris_suppressed_now(r.email)"));
    assert!(body.contains("iris_suppressed_now('@' .. string.lower(r.domain))"));
    // Attempts are far apart: an answer kept from the attempt before would let the mail
    // be tried once more. So this lookup never gives an old answer.
    let fresh = on
        .find("local iris_suppressed_now = kumo.memoize(")
        .expect("its own cache");
    let fresh = &on[fresh..hook];
    assert!(fresh.contains("ttl = '60 seconds'") && !fresh.contains("allow_stale_reads"));
    // Only mail that was submitted for sending: not Iris's own records, not inbound routes.
    assert!(body.contains("msg:get_meta('iris_received')"));
    assert!(body.contains("msg:get_meta('iris_route_kind') ~= nil"));
    assert_eq!(on.matches("kumo.on('requeue_message'").count(), 1);

    // Without the lookup there is nothing to ask.
    let no_lookup = ResolvedGlobalSettings {
        suppression_redis_url: String::new(),
        ..global(ending, true)
    };
    assert!(!policy(no_lookup).content.contains("requeue_message"));
}

#[test]
fn a_suppressed_domain_is_refused_like_a_suppressed_address() {
    let counting = CauseSwitches {
        count_attempts: true,
        ..Default::default()
    };
    let on = policy(global(counting, true)).content;
    assert!(on.contains(
        "(iris_is_suppressed(msg:recipient().email) or iris_is_suppressed('@' .. string.lower(msg:recipient().domain)))"
    ));
    assert!(on.contains("kumo.reject(550, '5.7.1 recipient is suppressed')"));
}

#[test]
fn mail_for_a_missing_domain_is_refused_when_it_arrives() {
    let refusing = CauseSwitches {
        count_attempts: true,
        end_waiting: true,
        refuse_missing_domains: true,
    };
    let on = policy(global(refusing, true)).content;
    // Only a plain "no such domain" refuses; any other failure lets the mail in.
    assert!(on.contains("pcall(kumo.dns.lookup_mx, domain)"));
    assert!(on.contains("string.find(tostring(res), 'NXDOMAIN', 1, true)"));
    assert!(on.contains("return 'unknown'"));
    assert!(on.contains("kumo.memoize(iris_domain_lookup"));
    // The answer names the recipient: KumoMTA's record of a refusal does not.
    assert!(on.contains("local who = ': <' .. msg:recipient().email .. '>'"));
    assert!(on.contains("kumo.reject(550, '5.1.2 iris: domain ' .. d .. ' does not exist' .. who)"));
    assert!(
        on.contains("kumo.reject(556, '5.1.10 iris: domain ' .. d .. ' accepts no mail' .. who)")
    );
    // After the mail is known to be for sending, before anything is done with it.
    let (received, lookup) = (
        on.find("kumo.on('smtp_server_message_received'").unwrap(),
        on.find("iris_domain_state(d)").unwrap(),
    );
    assert!(received < lookup);
    // What Iris recognises is what the policy says.
    use iris_core::cause::{recognise, Cause};
    for answer in [
        "550 5.1.2 iris: domain gone.test does not exist: <joe@gone.test>",
        "556 5.1.10 iris: domain gone.test accepts no mail: <joe@gone.test>",
    ] {
        assert_eq!(recognise(answer), Cause::DomainMissing);
    }
    let off = policy(global(
        CauseSwitches {
            refuse_missing_domains: false,
            ..refusing
        },
        true,
    ));
    assert!(!off.content.contains("lookup_mx"));
}

#[test]
fn mail_is_retried_only_so_long() {
    let with = |max_retry_secs| ResolvedGlobalSettings {
        max_retry_secs,
        ..Default::default()
    };
    let (off, on) = (policy(with(None)), policy(with(Some(172_800))));
    assert!(!off.content.contains("max_age"));
    assert_eq!(on.content.matches("max_age = '172800s',").count(), 1);
    assert_eq!(off.init_checksum, on.init_checksum, "a reload is enough");
}

#[test]
fn a_node_must_know_the_new_format() {
    let needs = |global: ResolvedGlobalSettings| {
        ConfigSnapshot {
            global,
            ..Default::default()
        }
        .needed_format()
    };
    assert_eq!(needs(global(ALL, true)), 5);
    let counting = CauseSwitches {
        count_attempts: true,
        ..Default::default()
    };
    assert_eq!(needs(global(counting, true)), 5);
    let retry = ResolvedGlobalSettings {
        max_retry_secs: Some(600),
        ..Default::default()
    };
    assert_eq!(needs(retry), 5);
    assert_eq!(CURRENT_POLICY_FORMAT, 5);
}

#[test]
fn the_whole_of_it_is_valid_together() {
    for redis in [true, false] {
        let everything = ResolvedGlobalSettings {
            max_retry_secs: Some(600),
            record_message_events: true,
            ..global(ALL, redis)
        };
        let twice = (policy(everything.clone()), policy(everything));
        assert_eq!(twice.0.content, twice.1.content, "deterministic");
    }
}
