//! Where the setup of a sending domain stands (spec 038 FR-003, FR-004): worked out from
//! the configuration and fresh checks, never remembered.

use serde::Serialize;

use crate::domain_health::{DomainCheck, HealthStatus};
use crate::onboarding::{Onboarding, OnboardingState, TestFate};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Done,
    /// Done, but something is recommended.
    Warning,
    Missing,
    /// Could not be checked now.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepState {
    pub step: u8,
    pub key: &'static str,
    pub title: &'static str,
    pub status: StepStatus,
    /// Activation needs it.
    pub required: bool,
    /// What was found, or what is missing.
    pub detail: String,
}

/// The chosen group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupState {
    pub enabled: bool,
    /// Enabled VMTAs in it.
    pub usable: usize,
}

/// The rule that sends the mail of the domain to the group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleState {
    pub enabled: bool,
    pub pool: String,
}

/// What the policy would do with a message of the domain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimOutcome {
    pub accepted: bool,
    pub pool: Option<String>,
    /// Domains it would be signed for.
    pub signed_for: Vec<String>,
    /// Why not, if it was not accepted.
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct StepInputs<'a> {
    pub onboarding: &'a Onboarding,
    /// The selector of the DKIM key, if the domain has one that is switched on.
    pub selector: Option<&'a str>,
    /// Fresh results of `dkim`, `spf`, `dmarc` and `mx`; empty if they were not run.
    pub checks: &'a [DomainCheck],
    /// The bounce domain if return addresses are signed.
    pub bounce_domain: Option<&'a str>,
    /// `None`: the chosen group does not exist.
    pub group: Option<GroupState>,
    pub rule: Option<RuleState>,
    /// `None`: it could not be run.
    pub simulation: Option<SimOutcome>,
    /// The configuration has changes that are not applied.
    pub pending_changes: bool,
    /// The last test and what became of it.
    pub test: Option<&'a TestFate>,
}

const TITLES: [(&str, &str, bool); 12] = [
    ("domain", "Add domain", true),
    ("dkim", "Generate DKIM keys", true),
    ("dns", "Configure DNS records", false),
    ("verify", "Verify SPF and DKIM", true),
    ("dmarc", "Configure DMARC", false),
    ("bounce_domain", "Configure bounce domain", false),
    ("group", "Select VMTA group", true),
    ("routing", "Configure routing", true),
    ("simulation", "Run policy simulation", true),
    ("test", "Send test message", true),
    ("delivery", "Verify delivery", true),
    ("activate", "Activate", false),
];

type Found = (StepStatus, String);

fn done(text: impl Into<String>) -> Found {
    (StepStatus::Done, text.into())
}
fn warning(text: impl Into<String>) -> Found {
    (StepStatus::Warning, text.into())
}
fn missing(text: impl Into<String>) -> Found {
    (StepStatus::Missing, text.into())
}
fn unknown(text: impl Into<String>) -> Found {
    (StepStatus::Unknown, text.into())
}

/// The twelve steps in their order.
#[must_use]
pub fn steps(i: &StepInputs<'_>) -> Vec<StepState> {
    let mut found = vec![
        done(format!("{} is being set up", i.onboarding.domain)),
        dkim(i),
        dns(i),
        verify(i),
        dmarc(i),
        bounce_domain(i),
        group(i),
        routing(i),
        simulation(i),
        test(i),
        delivery(i),
    ];
    found.push(activate(i, &found));
    TITLES
        .iter()
        .zip(found)
        .enumerate()
        .map(
            |(n, ((key, title, required), (status, detail)))| StepState {
                step: u8::try_from(n + 1).unwrap_or(u8::MAX),
                key,
                title,
                status,
                required: *required,
                detail,
            },
        )
        .collect()
}

/// The required steps that are not done, by key.
#[must_use]
pub fn missing_required(steps: &[StepState]) -> Vec<&'static str> {
    steps
        .iter()
        .filter(|s| s.required && !matches!(s.status, StepStatus::Done | StepStatus::Warning))
        .map(|s| s.key)
        .collect()
}

/// The first step that still needs something, if any.
#[must_use]
pub fn next_step(steps: &[StepState]) -> Option<&StepState> {
    steps
        .iter()
        .find(|s| matches!(s.status, StepStatus::Missing | StepStatus::Unknown))
}

fn check<'a>(i: &'a StepInputs<'_>, name: &str) -> Option<&'a DomainCheck> {
    i.checks.iter().find(|c| c.check == name)
}

fn dkim(i: &StepInputs<'_>) -> Found {
    match i.selector {
        Some(selector) => done(format!("Iris has a key with the selector {selector}")),
        None => missing("the domain has no DKIM key that is switched on"),
    }
}

fn dns(i: &StepInputs<'_>) -> Found {
    if i.selector.is_none() {
        return missing("there are no records to show before there is a key");
    }
    let open: Vec<&str> = ["dkim", "spf", "dmarc"]
        .into_iter()
        .filter(|name| check(i, name).is_none_or(|c| c.status != HealthStatus::Ok))
        .collect();
    if open.is_empty() {
        done("all records are published")
    } else {
        warning(format!("still to publish or correct: {}", open.join(", ")))
    }
}

/// What a check of the DNS found, in the words of a step.
fn of_check(c: &DomainCheck, name: &str) -> Found {
    // What to do about it is told with the record itself.
    let found = format!("{name}: {}", c.detail);
    match c.status {
        HealthStatus::Ok => done(found),
        HealthStatus::Warning => warning(found),
        HealthStatus::Failing => missing(found),
        HealthStatus::Unknown => unknown(format!("{name}: the DNS did not answer")),
    }
}

fn verify(i: &StepInputs<'_>) -> Found {
    let (Some(dkim), Some(spf)) = (check(i, "dkim"), check(i, "spf")) else {
        return unknown("the DNS was not checked yet");
    };
    let parts = [of_check(dkim, "DKIM"), of_check(spf, "SPF")];
    let worst = [
        StepStatus::Missing,
        StepStatus::Unknown,
        StepStatus::Warning,
    ]
    .into_iter()
    .find(|s| parts.iter().any(|(status, _)| status == s))
    .unwrap_or(StepStatus::Done);
    let text: Vec<String> = parts.into_iter().map(|(_, text)| text).collect();
    (worst, text.join(" · "))
}

fn dmarc(i: &StepInputs<'_>) -> Found {
    let skipped = i.onboarding.skipped.iter().any(|s| s == "dmarc");
    match check(i, "dmarc").map(|c| of_check(c, "DMARC")) {
        Some((StepStatus::Done, text)) => done(text),
        Some((StepStatus::Unknown, text)) => unknown(text),
        Some((_, text)) if skipped => warning(format!("{text} (left out on purpose)")),
        Some((_, text)) => warning(format!("{text}. Recommended, not required.")),
        None => unknown("the DNS was not checked yet"),
    }
}

fn bounce_domain(i: &StepInputs<'_>) -> Found {
    match i.bounce_domain {
        Some(domain) => done(format!("bounces come back to {domain}")),
        None if i.onboarding.skipped.iter().any(|s| s == "bounce_domain") => {
            warning("no bounce domain (left out on purpose): bounces go to the sender address")
        }
        None => warning(
            "return addresses are not signed, so bounces go to the sender address. \
             Recommended, not required.",
        ),
    }
}

fn group(i: &StepInputs<'_>) -> Found {
    let Some(pool) = &i.onboarding.pool else {
        return missing("no group is chosen");
    };
    match &i.group {
        None => missing(format!("the group {pool} does not exist any more")),
        Some(g) if !g.enabled => missing(format!("the group {pool} is switched off")),
        Some(g) if g.usable == 0 => missing(format!("the group {pool} has no VMTA that is on")),
        Some(g) => done(format!("{pool}, with {} sending IP(s)", g.usable)),
    }
}

fn routing(i: &StepInputs<'_>) -> Found {
    let (Some(pool), Some(rule)) = (&i.onboarding.pool, &i.rule) else {
        return missing("there is no rule that sends the mail of this domain to a group");
    };
    if &rule.pool != pool {
        return missing(format!(
            "the rule of this domain sends to {}, not to {pool}",
            rule.pool
        ));
    }
    match (rule.enabled, i.onboarding.state) {
        (true, _) => done(format!("mail from this domain goes to {pool}")),
        (false, OnboardingState::Active) => missing("the rule of this domain is switched off"),
        (false, _) => done(format!(
            "the rule to {pool} is ready and is switched on when you activate"
        )),
    }
}

fn simulation(i: &StepInputs<'_>) -> Found {
    let Some(pool) = &i.onboarding.pool else {
        return missing("choose a group first");
    };
    let Some(sim) = &i.simulation else {
        return unknown("the simulation could not be run now");
    };
    if !sim.accepted {
        return missing(format!("the policy would refuse the message: {}", sim.text));
    }
    if sim.pool.as_deref() != Some(pool.as_str()) {
        let went = sim.pool.as_deref().unwrap_or("no group");
        return missing(format!("the message would go to {went}, not to {pool}"));
    }
    if !sim.signed_for.contains(&i.onboarding.domain) {
        return missing("the message would not be signed for this domain");
    }
    done(format!(
        "accepted, sent through {pool}, signed for {}",
        i.onboarding.domain
    ))
}

fn test(i: &StepInputs<'_>) -> Found {
    if i.test.is_some() {
        return done("a test message was sent");
    }
    if i.pending_changes {
        return missing("use Apply config first: the test needs the applied configuration");
    }
    missing("no test message was sent yet")
}

fn delivery(i: &StepInputs<'_>) -> Found {
    let Some(fate) = i.test else {
        return missing("send a test message first");
    };
    let answer = fate.answer.as_deref().unwrap_or_default();
    let through = fate.source.as_deref().map(|s| format!(" through {s}"));
    match fate.status.as_str() {
        "delivered" => done(format!(
            "delivered{}: {answer}",
            through.unwrap_or_default()
        )),
        "deferred" => missing(format!("the receiver put it off: {answer}")),
        "bounced" => missing(format!("the receiver refused it: {answer}")),
        "expired" => missing("it was given up after waiting too long"),
        "accepted" => unknown("it waits for its first attempt"),
        _ => unknown("nothing is logged about it yet"),
    }
}

fn activate(i: &StepInputs<'_>, before: &[Found]) -> Found {
    if i.onboarding.state == OnboardingState::Active {
        return done("this domain is active");
    }
    let open = TITLES
        .iter()
        .zip(before)
        .filter(|((_, _, required), (status, _))| {
            *required && !matches!(status, StepStatus::Done | StepStatus::Warning)
        })
        .count();
    match open {
        0 => missing("everything required is done: you can activate"),
        n => missing(format!("{n} required step(s) are not done")),
    }
}
