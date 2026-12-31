//! Spec 038: the state of the twelve steps follows from what is there.

use chrono::Utc;
use iris_core::domain_health::{DomainCheck, HealthStatus};
use iris_core::onboarding::{Onboarding, OnboardingState, TestFate};
use iris_core::onboarding_steps::{
    missing_required, next_step, steps, GroupState, RuleState, SimOutcome, StepInputs, StepStatus,
};

fn onboarding() -> Onboarding {
    Onboarding {
        domain: "new.example".into(),
        state: OnboardingState::InProgress,
        pool: Some("bulk".into()),
        listeners: vec![],
        test_recipient: None,
        skipped: vec![],
        created_dkim: true,
        created_rule: None,
        test_token: "t".into(),
        started_by: "o@example.test".into(),
        started_at: Utc::now(),
        activated_by: None,
        activated_at: None,
        updated_at: Utc::now(),
    }
}

fn check(name: &str, status: HealthStatus, detail: &str) -> DomainCheck {
    DomainCheck {
        check: name.into(),
        status,
        detail: detail.into(),
        advice: String::new(),
        expected: None,
        last_known: None,
    }
}

fn all_ok() -> Vec<DomainCheck> {
    ["dkim", "spf", "dmarc", "mx"]
        .into_iter()
        .map(|n| check(n, HealthStatus::Ok, "found"))
        .collect()
}

fn delivered() -> TestFate {
    TestFate {
        status: "delivered".into(),
        answer: Some("250 ok".into()),
        source: Some("vmta-1".into()),
        ..TestFate::default()
    }
}

/// Everything in place.
fn inputs<'a>(o: &'a Onboarding, checks: &'a [DomainCheck], fate: &'a TestFate) -> StepInputs<'a> {
    StepInputs {
        onboarding: o,
        selector: Some("s20261230"),
        checks,
        bounce_domain: Some("bounce.example"),
        group: Some(GroupState {
            enabled: true,
            usable: 2,
        }),
        rule: Some(RuleState {
            enabled: false,
            pool: "bulk".into(),
        }),
        simulation: Some(SimOutcome {
            accepted: true,
            pool: Some("bulk".into()),
            signed_for: vec!["new.example".into()],
            text: String::new(),
        }),
        pending_changes: false,
        test: Some(fate),
    }
}

fn status(all: &[iris_core::onboarding_steps::StepState], key: &str) -> StepStatus {
    all.iter().find(|s| s.key == key).unwrap().status
}

#[test]
fn with_everything_in_place_only_activation_is_left() {
    let (o, checks, fate) = (onboarding(), all_ok(), delivered());
    let all = steps(&inputs(&o, &checks, &fate));
    assert_eq!(all.len(), 12);
    assert_eq!(
        all.iter().map(|s| s.step).collect::<Vec<_>>(),
        (1..=12).collect::<Vec<_>>()
    );
    assert!(missing_required(&all).is_empty(), "{all:#?}");
    assert_eq!(next_step(&all).unwrap().key, "activate");
    assert!(all[..11].iter().all(|s| s.status == StepStatus::Done));
}

#[test]
fn a_fresh_onboarding_names_what_is_missing() {
    let o = Onboarding {
        pool: None,
        ..onboarding()
    };
    let all = steps(&StepInputs {
        onboarding: &o,
        selector: Some("s1"),
        checks: &[],
        bounce_domain: None,
        group: None,
        rule: None,
        simulation: None,
        pending_changes: true,
        test: None,
    });
    assert_eq!(status(&all, "dkim"), StepStatus::Done);
    assert_eq!(status(&all, "verify"), StepStatus::Unknown);
    assert_eq!(status(&all, "bounce_domain"), StepStatus::Warning);
    assert_eq!(status(&all, "group"), StepStatus::Missing);
    assert_eq!(
        missing_required(&all),
        [
            "verify",
            "group",
            "routing",
            "simulation",
            "test",
            "delivery"
        ]
    );
    let test = all.iter().find(|s| s.key == "test").unwrap();
    assert!(test.detail.contains("Apply config"), "{}", test.detail);
    assert!(all.iter().all(|s| !s.detail.is_empty()));
}

#[test]
fn dns_that_does_not_answer_is_unknown_and_never_wrong() {
    let (o, fate) = (onboarding(), delivered());
    let checks: Vec<_> = ["dkim", "spf", "dmarc", "mx"]
        .into_iter()
        .map(|n| check(n, HealthStatus::Unknown, ""))
        .collect();
    let all = steps(&inputs(&o, &checks, &fate));
    assert_eq!(status(&all, "verify"), StepStatus::Unknown);
    assert_eq!(status(&all, "dmarc"), StepStatus::Unknown);
    assert_eq!(missing_required(&all), ["verify"]);
}

#[test]
fn a_wrong_key_blocks_and_missing_dmarc_only_warns() {
    let (o, fate) = (onboarding(), delivered());
    let mut checks = all_ok();
    checks[0] = check("dkim", HealthStatus::Failing, "the published key differs");
    checks[2] = check("dmarc", HealthStatus::Failing, "no record");
    let all = steps(&inputs(&o, &checks, &fate));
    assert_eq!(status(&all, "verify"), StepStatus::Missing);
    let verify = all.iter().find(|s| s.key == "verify").unwrap();
    assert!(verify.detail.contains("the published key differs"));
    assert_eq!(status(&all, "dmarc"), StepStatus::Warning);
    assert_eq!(status(&all, "dns"), StepStatus::Warning);
    assert_eq!(missing_required(&all), ["verify"]);
}

#[test]
fn the_group_must_exist_and_have_a_sending_ip() {
    let (o, checks, fate) = (onboarding(), all_ok(), delivered());
    for group in [
        None,
        Some(GroupState {
            enabled: true,
            usable: 0,
        }),
        Some(GroupState {
            enabled: false,
            usable: 2,
        }),
    ] {
        let all = steps(&StepInputs {
            group,
            ..inputs(&o, &checks, &fate)
        });
        assert_eq!(status(&all, "group"), StepStatus::Missing);
    }
}

#[test]
fn the_rule_must_lead_to_the_chosen_group() {
    let (o, checks, fate) = (onboarding(), all_ok(), delivered());
    let other = Some(RuleState {
        enabled: true,
        pool: "other".into(),
    });
    let all = steps(&StepInputs {
        rule: other,
        ..inputs(&o, &checks, &fate)
    });
    assert_eq!(status(&all, "routing"), StepStatus::Missing);
    // Switched off is right before activation and wrong after it.
    let active = Onboarding {
        state: OnboardingState::Active,
        ..onboarding()
    };
    let all = steps(&inputs(&active, &checks, &fate));
    assert_eq!(status(&all, "routing"), StepStatus::Missing);
    let on = Some(RuleState {
        enabled: true,
        pool: "bulk".into(),
    });
    let all = steps(&StepInputs {
        rule: on,
        ..inputs(&active, &checks, &fate)
    });
    assert_eq!(status(&all, "routing"), StepStatus::Done);
    assert_eq!(status(&all, "activate"), StepStatus::Done);
}

#[test]
fn the_simulation_must_show_group_and_signature() {
    let (o, checks, fate) = (onboarding(), all_ok(), delivered());
    let good = inputs(&o, &checks, &fate).simulation.unwrap();
    for sim in [
        SimOutcome {
            accepted: false,
            text: "550 no".into(),
            ..good.clone()
        },
        SimOutcome {
            pool: Some("other".into()),
            ..good.clone()
        },
        SimOutcome {
            pool: None,
            ..good.clone()
        },
        SimOutcome {
            signed_for: vec!["else.example".into()],
            ..good.clone()
        },
    ] {
        let all = steps(&StepInputs {
            simulation: Some(sim),
            ..inputs(&o, &checks, &fate)
        });
        assert_eq!(status(&all, "simulation"), StepStatus::Missing);
    }
    let all = steps(&StepInputs {
        simulation: None,
        ..inputs(&o, &checks, &fate)
    });
    assert_eq!(status(&all, "simulation"), StepStatus::Unknown);
}

#[test]
fn only_a_delivered_test_counts() {
    let (o, checks) = (onboarding(), all_ok());
    for (fate, expected) in [
        ("deferred", StepStatus::Missing),
        ("bounced", StepStatus::Missing),
        ("expired", StepStatus::Missing),
        ("accepted", StepStatus::Unknown),
        ("unknown", StepStatus::Unknown),
    ] {
        let fate = TestFate {
            status: fate.into(),
            answer: Some("452 full".into()),
            ..TestFate::default()
        };
        let all = steps(&inputs(&o, &checks, &fate));
        assert_eq!(status(&all, "delivery"), expected, "{}", fate.status);
        assert_eq!(missing_required(&all), ["delivery"]);
    }
}
