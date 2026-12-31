//! Spec 037: what a failure means for its recipient, by the policy of its cause.

use iris_core::bounce_rule::{BounceRuleSettings, RuleAction};
use iris_core::cause::Cause;
use iris_core::cause_policy::{judge, CausePolicy, Failed, Mode};
use iris_core::entity::GlobalSettings;
use iris_core::BounceRule;
use uuid::Uuid;

const FULL: &str = "452 4.2.2 The recipient's inbox is out of storage space.";
const MISSING: &str = "550 5.1.1 User unknown";
const BLOCKED: &str = "550 5.7.1 Client host [203.0.113.5] blocked using zen.spamhaus.org";
const FINAL: Failed = Failed::Finally { expired: false };

fn policy(cause: Cause, mode: Mode) -> CausePolicy {
    CausePolicy {
        mode,
        ..CausePolicy::default_for(cause).expect("has a policy")
    }
}

fn rule(pattern: &str, action: RuleAction, cause: Option<Cause>) -> BounceRule {
    BounceRule {
        id: Uuid::new_v4(),
        position: 1,
        settings: BounceRuleSettings {
            pattern: pattern.into(),
            note: String::new(),
            action,
            min_attempts: 1,
            suppress_ttl: None,
            enabled: true,
            cause,
        },
    }
}

#[test]
fn the_defaults_are_as_planned() {
    let all = CausePolicy::defaults();
    let of = |cause| all.iter().find(|p| p.cause == cause).expect("there");
    assert_eq!(all.len(), 4, "only what can suppress has a policy");
    let domain = of(Cause::DomainMissing);
    assert_eq!((domain.mode, domain.threshold), (Mode::On, 1));
    assert_eq!(domain.durations, [30 * 86_400]);
    let full = of(Cause::MailboxFull);
    assert_eq!((full.mode, full.threshold), (Mode::Watch, 3));
    assert_eq!(full.period_secs, Some(72 * 3_600));
    assert_eq!(full.durations, [7 * 86_400, 30 * 86_400]);
    assert_eq!(of(Cause::MailboxMissing).mode, Mode::On);
    assert!(CausePolicy::default_for(Cause::SenderBlocked).is_none());
    for p in all {
        p.checked().expect("valid");
    }
}

#[test]
fn a_policy_is_checked() {
    let good = policy(Cause::MailboxFull, Mode::On);
    let bad = [
        CausePolicy {
            threshold: 0,
            ..good.clone()
        },
        CausePolicy {
            threshold: 101,
            ..good.clone()
        },
        CausePolicy {
            period_secs: None,
            ..good.clone()
        },
        CausePolicy {
            period_secs: Some(59),
            ..good.clone()
        },
        CausePolicy {
            period_secs: Some(30 * 86_400 + 1),
            ..good.clone()
        },
        CausePolicy {
            threshold: 1,
            ..good.clone()
        },
        CausePolicy {
            durations: vec![],
            ..good.clone()
        },
        CausePolicy {
            durations: vec![60; 4],
            ..good.clone()
        },
        CausePolicy {
            durations: vec![59],
            ..good.clone()
        },
        CausePolicy {
            durations: vec![0, 60],
            ..good.clone()
        },
        CausePolicy {
            cause: Cause::SenderBlocked,
            ..good.clone()
        },
        CausePolicy {
            cause: Cause::Unknown,
            ..good.clone()
        },
    ];
    for p in bad {
        assert!(p.clone().checked().is_err(), "{p:?}");
    }
    let at_once = CausePolicy {
        threshold: 1,
        period_secs: None,
        durations: vec![3_600, 0],
        ..good
    };
    at_once.checked().expect("for good may only come last");
}

#[test]
fn a_policy_that_is_on_takes_the_failure() {
    let policies = [policy(Cause::MailboxFull, Mode::On)];
    let settings = GlobalSettings::default();
    for kind in [FINAL, Failed::Attempt] {
        let j = judge(&[], &policies, &settings, FULL, kind);
        assert_eq!(j.cause, Cause::MailboxFull);
        assert_eq!(j.policy.map(|p| p.mode), Some(Mode::On));
        assert!(j.legacy.is_none(), "not judged twice");
    }
}

#[test]
fn watch_only_records_and_leaves_the_rest_as_before() {
    let policies = [policy(Cause::MailboxFull, Mode::Watch)];
    let settings = GlobalSettings::default();
    let j = judge(&[], &policies, &settings, "552 5.2.2 Mailbox full", FINAL);
    assert_eq!(j.policy.map(|p| p.mode), Some(Mode::Watch));
    assert!(j.legacy.is_some(), "a final failure is judged as before");
    let j = judge(&[], &policies, &settings, FULL, Failed::Attempt);
    assert_eq!(j.policy.map(|p| p.mode), Some(Mode::Watch));
    assert!(j.legacy.is_none(), "an attempt had no consequence before");
}

#[test]
fn without_a_policy_all_is_as_before() {
    let settings = GlobalSettings::default();
    let off = [policy(Cause::MailboxMissing, Mode::Off)];
    for policies in [&[][..], &off[..]] {
        let j = judge(&[], policies, &settings, MISSING, FINAL);
        assert_eq!(j.cause, Cause::MailboxMissing);
        assert!(j.policy.is_none());
        assert!(j.legacy.is_some());
        let j = judge(&[], policies, &settings, MISSING, Failed::Attempt);
        assert!(j.policy.is_none() && j.legacy.is_none());
    }
}

#[test]
fn a_blocked_sender_never_reaches_a_policy() {
    // Even a policy that should not exist does nothing.
    let rogue = CausePolicy {
        cause: Cause::SenderBlocked,
        ..policy(Cause::MailboxMissing, Mode::On)
    };
    let rogue = [rogue];
    let j = judge(&[], &rogue, &GlobalSettings::default(), BLOCKED, FINAL);
    assert_eq!(j.cause, Cause::SenderBlocked);
    assert!(j.policy.is_none());
}

#[test]
fn a_rule_can_give_the_cause() {
    let rules = [rule(
        "mailbox is taking a nap",
        RuleAction::Assign,
        Some(Cause::MailboxFull),
    )];
    let policies = [policy(Cause::MailboxFull, Mode::On)];
    let settings = GlobalSettings::default();
    let j = judge(
        &rules,
        &policies,
        &settings,
        "450 mailbox is taking a nap",
        Failed::Attempt,
    );
    assert_eq!(j.cause, Cause::MailboxFull);
    assert_eq!(j.assigned_by.map(|r| r.id), Some(rules[0].id));
    assert!(j.policy.is_some());
    // The rule goes before Iris's own recognition.
    let rules = [rule("5.1.1", RuleAction::Assign, Some(Cause::Temporary))];
    let all = CausePolicy::defaults();
    let j = judge(&rules, &all, &settings, MISSING, FINAL);
    assert_eq!(j.cause, Cause::Temporary);
    assert!(j.policy.is_none());
}

#[test]
fn a_rule_of_before_keeps_its_effect() {
    let rules = [rule("5.1.1", RuleAction::Ignore, None)];
    let all = CausePolicy::defaults();
    let settings = GlobalSettings::default();
    let j = judge(&rules, &all, &settings, MISSING, FINAL);
    assert_eq!(j.cause, Cause::MailboxMissing, "the cause is still shown");
    assert!(j.policy.is_none(), "the rule decides, not the policy");
    let legacy = j.legacy.expect("judged by the rule");
    assert_eq!(legacy.rule.map(|r| r.id), Some(rules[0].id));
    let j = judge(&rules, &all, &settings, MISSING, Failed::Attempt);
    assert!(j.policy.is_none() && j.legacy.is_none());
}

#[test]
fn an_expired_message_proves_nothing() {
    let all = CausePolicy::defaults();
    let answer = "551 Next delivery time would be 7d after creation, which exceeds max_age=7d";
    let j = judge(
        &[],
        &all,
        &GlobalSettings::default(),
        answer,
        Failed::Finally { expired: true },
    );
    assert!(j.policy.is_none());
    assert!(j.legacy.is_some());
}

#[test]
fn a_rule_must_say_its_cause_exactly_when_it_assigns() {
    let ok = rule("5.2.2", RuleAction::Assign, Some(Cause::MailboxFull)).settings;
    ok.clone().checked().expect("valid");
    for (action, cause) in [
        (RuleAction::Assign, None),
        (RuleAction::Assign, Some(Cause::Unknown)),
        (RuleAction::Suppress, Some(Cause::MailboxFull)),
        (RuleAction::Ignore, Some(Cause::Temporary)),
    ] {
        let bad = BounceRuleSettings {
            action,
            cause,
            ..ok.clone()
        };
        assert!(bad.checked().is_err(), "{action:?} {cause:?}");
    }
}
