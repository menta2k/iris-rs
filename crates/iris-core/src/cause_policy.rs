//! What a cause of failed deliveries means for the recipient (spec 037): whether it
//! suppresses, after how many failures within which time, and for how long.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::bounce_rule::{decide, first_match, span, BounceRule, Decision, RuleAction};
use crate::cause::{recognise, Cause};
use crate::entity::GlobalSettings;
use crate::{DomainError, DomainResult};

/// One minute to 30 days.
const PERIOD_SECS: std::ops::RangeInclusive<u32> = 60..=2_592_000;
/// One minute to ten years; 0 is for good.
const DURATION_SECS: std::ops::RangeInclusive<u32> = 60..=315_360_000;
pub const MAX_DURATIONS: usize = 3;
const DAY: u32 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    /// Records what would have been suppressed, and suppresses nothing.
    Watch,
    On,
}

impl Mode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Watch => "watch",
            Self::On => "on",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Off, Self::Watch, Self::On]
            .into_iter()
            .find(|m| m.as_str() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CausePolicy {
    pub cause: Cause,
    pub mode: Mode,
    /// So many failures within the period suppress. 1: the first one does.
    pub threshold: u32,
    /// `None` exactly when the threshold is 1.
    pub period_secs: Option<u32>,
    /// For the first, the second and every later suppression of the same address.
    /// 0: for good, which can only come last.
    pub durations: Vec<u32>,
}

impl CausePolicy {
    /// What a new installation starts with. `None`: the cause never suppresses.
    #[must_use]
    pub fn default_for(cause: Cause) -> Option<Self> {
        let at_once = |durations: &[u32]| Self {
            cause,
            mode: Mode::On,
            threshold: 1,
            period_secs: None,
            durations: durations.to_vec(),
        };
        match cause {
            Cause::DomainMissing | Cause::MailboxMissing | Cause::MailboxDisabled => {
                Some(at_once(&[30 * DAY]))
            }
            Cause::MailboxFull => Some(Self {
                mode: Mode::Watch,
                threshold: 3,
                period_secs: Some(3 * DAY),
                ..at_once(&[7 * DAY, 30 * DAY])
            }),
            _ => None,
        }
    }

    #[must_use]
    pub fn defaults() -> Vec<Self> {
        Cause::ALL
            .into_iter()
            .filter_map(Self::default_for)
            .collect()
    }

    /// # Errors
    /// Validation, for people.
    pub fn checked(self) -> DomainResult<Self> {
        let refuse = |text: &str| Err(DomainError::validation(text));
        if !self.cause.can_suppress() {
            return refuse("this cause never suppresses a recipient");
        }
        if !(1..=100).contains(&self.threshold) {
            return refuse("the number of failures must be from 1 to 100");
        }
        match self.period_secs {
            None if self.threshold > 1 => {
                return refuse("say within which time the failures must happen");
            }
            Some(_) if self.threshold == 1 => {
                return refuse("the first failure suppresses at once; leave the time out");
            }
            Some(p) if !PERIOD_SECS.contains(&p) => {
                return refuse("the time for the failures must be from one minute to 30 days");
            }
            _ => {}
        }
        if !(1..=MAX_DURATIONS).contains(&self.durations.len()) {
            return refuse("give one to three durations");
        }
        let last = self.durations.len() - 1;
        for (i, d) in self.durations.iter().enumerate() {
            if *d == 0 && i != last {
                return refuse("only the last duration can be for good");
            }
            if *d != 0 && !DURATION_SECS.contains(d) {
                return refuse("a duration must be from one minute to ten years");
            }
        }
        Ok(self)
    }
}

impl CausePolicy {
    /// `at once, for 30 days`, or `after 3 such failures within 3 days, for 7 days, then
    /// for 30 days`.
    #[must_use]
    pub fn describe(&self) -> String {
        let when = match self.period_secs {
            Some(period) if self.threshold > 1 => format!(
                "after {} such failures within {}",
                self.threshold,
                span(u64::from(period))
            ),
            _ => "at once".to_string(),
        };
        let lasts = |secs: &u32| match secs {
            0 => "for good".to_string(),
            secs => format!("for {}", span(u64::from(*secs))),
        };
        let durations: Vec<String> = self.durations.iter().map(lasts).collect();
        format!("{when}, {}", durations.join(", then "))
    }
}

impl Judgement<'_> {
    /// `policy`: the policy of the cause decides. `watch`: it only records. `as_before`:
    /// neither.
    #[must_use]
    pub fn outcome(&self) -> &'static str {
        match self.policy.map(|p| p.mode) {
            Some(Mode::On) => "policy",
            Some(Mode::Watch) => "watch",
            _ => "as_before",
        }
    }

    /// What happens to the recipient, for people.
    #[must_use]
    pub fn summary(&self) -> String {
        let cause = self.cause.label();
        let what = if self.cause == Cause::DomainMissing {
            "The whole domain (if Iris's own lookup found it missing, else the address)"
        } else {
            "The address"
        };
        let own_rule = self.legacy.as_ref().and_then(|d| d.rule);
        match (self.policy, own_rule) {
            (Some(p), _) if p.mode == Mode::On => format!(
                "{cause}. {what} is suppressed {}. Failed attempts count as well as final failures.",
                p.describe()
            ),
            (Some(p), _) => format!(
                "{cause}. The policy of this cause only watches: it would suppress {}, and records that instead. A final failure is judged as before.",
                p.describe()
            ),
            (None, Some(rule)) => format!("{cause}. Rule {} decides, as before.", rule.position),
            (None, None) if self.cause.can_suppress() => format!(
                "{cause}. The policy of this cause is off: a final failure is judged as before, and a failed attempt has no consequence."
            ),
            (None, None) => format!(
                "{cause}. This cause never suppresses the recipient by itself: a final failure is judged as before, and a failed attempt has no consequence."
            ),
        }
    }
}

/// How a delivery failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// The message is given up. `expired`: because it waited too long.
    Finally { expired: bool },
    /// The message is tried again later.
    Attempt,
}

/// What a failure means.
#[derive(Debug, Clone)]
pub struct Judgement<'a> {
    pub cause: Cause,
    /// The rule that gave the cause; `None`: Iris recognised it.
    pub assigned_by: Option<&'a BounceRule>,
    /// The policy that counts this failure: on, or on watch.
    pub policy: Option<&'a CausePolicy>,
    /// The judgement of before spec 037. Only for a final failure that no policy takes.
    pub legacy: Option<Decision<'a>>,
}

/// Judge a failure by the answer of the other server: the first rule that matches, else
/// Iris's own recognition, give the cause; the policy of the cause decides.
#[must_use]
pub fn judge<'a>(
    rules: &'a [BounceRule],
    policies: &'a [CausePolicy],
    settings: &GlobalSettings,
    answer: &str,
    failed: Failed,
) -> Judgement<'a> {
    let rule = first_match(rules, answer);
    let assigned = rule.and_then(|r| Some((r, r.settings.cause?)));
    let cause = assigned.map_or_else(|| recognise(answer), |(_, cause)| cause);
    // A rule with an effect of its own decides alone, as before.
    let own_rule = rule.is_some_and(|r| r.settings.action != RuleAction::Assign);
    let policy = policies
        .iter()
        .find(|p| p.cause == cause && p.mode != Mode::Off)
        .filter(|_| cause.can_suppress() && !own_rule);
    let legacy = match failed {
        Failed::Finally { expired } if policy.is_none_or(|p| p.mode == Mode::Watch) => {
            Some(decide(rules, settings, answer, expired))
        }
        _ => None,
    };
    Judgement {
        cause,
        assigned_by: assigned.map(|(rule, _)| rule),
        policy,
        legacy,
    }
}

/// A failure to count towards the threshold of its cause, with all that is needed to
/// act when it is reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CauseCount {
    pub cause: Cause,
    /// What is suppressed: the address, or `@domain`.
    pub target: String,
    /// Only record what would have happened.
    pub watch: bool,
    pub threshold: u32,
    pub period_secs: Option<u32>,
    pub durations: Vec<u32>,
    /// The `source` of the suppression.
    pub source: String,
}

impl CauseCount {
    #[must_use]
    pub fn new(policy: &CausePolicy, target: String, source: &str) -> Self {
        Self {
            cause: policy.cause,
            target,
            watch: policy.mode == Mode::Watch,
            threshold: policy.threshold,
            period_secs: policy.period_secs,
            durations: policy.durations.clone(),
            source: source.to_string(),
        }
    }
}

/// What a policy did, or would have done on watch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CauseEvent {
    pub at: DateTime<Utc>,
    pub cause: Cause,
    pub target: String,
    /// False: only watched.
    pub suppressed: bool,
    pub failures: u32,
    /// Which of the durations, from 1.
    pub step: u32,
}

/// The numbers of one cause over the last days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct CauseNumbers {
    pub failures: u64,
    pub suppressed: u64,
    pub would: u64,
}

#[async_trait]
pub trait CausePolicyRepository: Send + Sync {
    /// One per cause that can suppress.
    async fn list(&self) -> DomainResult<Vec<CausePolicy>>;
    async fn set(&self, policy: CausePolicy) -> DomainResult<CausePolicy>;
    /// Failures, suppressions and watched ones per cause over the last `days`.
    async fn numbers(&self, days: u32) -> DomainResult<Vec<(Cause, CauseNumbers)>>;
    /// The latest first.
    async fn events(&self, limit: u32) -> DomainResult<Vec<CauseEvent>> {
        self.events_for_address(limit, None).await
    }
    /// Include decisions for the exact address and its whole-domain suppression scope.
    async fn events_for_address(
        &self,
        limit: u32,
        address: Option<&str>,
    ) -> DomainResult<Vec<CauseEvent>>;
}
