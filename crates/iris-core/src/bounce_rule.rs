//! What a final delivery failure means for its recipient: the operator's own rules in their
//! order (spec 018), then Iris's own decision (spec 009 FR-018).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::bounce_fault::{bounce_fault, status_codes, without_addresses, BounceFault};
use crate::cause::Cause;
use crate::entity::GlobalSettings;
use crate::{DomainError, DomainResult};

pub const MAX_BOUNCE_RULES: usize = 200;
const MAX_NOTE_CHARS: usize = 200;
/// One minute to ten years.
const TTL_SECS: std::ops::RangeInclusive<u32> = 60..=315_360_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleAction {
    /// Suppress, after `min_attempts` such failures.
    Suppress,
    /// Count as an unclear failure.
    Soft,
    /// No consequences.
    Ignore,
    /// Give the answer a cause; the policy of the cause decides (spec 037).
    Assign,
}

impl RuleAction {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Suppress => "suppress",
            Self::Soft => "soft",
            Self::Ignore => "ignore",
            Self::Assign => "assign",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BounceRule {
    pub id: Uuid,
    /// 1 decides first.
    pub position: i32,
    #[serde(flatten)]
    pub settings: BounceRuleSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BounceRuleSettings {
    /// `5.2.2`, `5.7.*`, `550`, or a part of the answer in any letter case.
    pub pattern: String,
    pub note: String,
    pub action: RuleAction,
    /// Only for [`RuleAction::Suppress`].
    pub min_attempts: u32,
    /// Seconds; `None`: as in Global settings. Only for [`RuleAction::Suppress`].
    pub suppress_ttl: Option<u32>,
    pub enabled: bool,
    /// Exactly for [`RuleAction::Assign`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<Cause>,
}

impl BounceRuleSettings {
    /// The same with superfluous spaces removed.
    ///
    /// # Errors
    /// Validation, for people.
    pub fn checked(self) -> DomainResult<Self> {
        let refuse = |text: &str| Err(DomainError::validation(text));
        let pattern = collapse(&self.pattern);
        if !(3..=200).contains(&pattern.chars().count()) || pattern.contains(char::is_control) {
            return refuse("the pattern must have 3 to 200 characters");
        }
        let numeric = pattern
            .chars()
            .all(|c| c.is_ascii_digit() || ".*".contains(c));
        if numeric && matches!(Pattern::of(&pattern), Pattern::Text(_)) {
            return refuse("write status codes like 5.2.2, 5.7.* or 550");
        }
        let note = self.note.trim().to_string();
        if note.chars().count() > MAX_NOTE_CHARS || note.contains(char::is_control) {
            return refuse("the note can have up to 200 characters");
        }
        if !(1..=100).contains(&self.min_attempts) {
            return refuse("the number of failures must be from 1 to 100");
        }
        if self.suppress_ttl.is_some_and(|t| !TTL_SECS.contains(&t)) {
            return refuse("the time must be from one minute to ten years");
        }
        match (self.action, self.cause) {
            (RuleAction::Assign, None | Some(Cause::Unknown)) => {
                return refuse("say which cause the rule gives");
            }
            (RuleAction::Assign, Some(_)) => {}
            (_, Some(_)) => return refuse("only a rule that gives a cause has one"),
            (_, None) => {}
        }
        Ok(Self {
            pattern,
            note,
            ..self
        })
    }
}

enum Pattern<'a> {
    /// `None`: any detail.
    Status(u8, u16, Option<u16>),
    Reply(&'a str),
    Text(&'a str),
}

impl<'a> Pattern<'a> {
    fn of(pattern: &'a str) -> Self {
        if let [class, subject, detail] = pattern.split('.').collect::<Vec<_>>()[..] {
            let detail = if detail == "*" {
                Some(None)
            } else {
                detail.parse().ok().map(Some)
            };
            if let (Ok(class @ (4 | 5)), Ok(subject), Some(detail)) =
                (class.parse(), subject.parse(), detail)
            {
                return Self::Status(class, subject, detail);
            }
        }
        let reply = pattern.len() == 3
            && pattern.starts_with(['4', '5'])
            && pattern.chars().all(|c| c.is_ascii_digit());
        if reply {
            Self::Reply(pattern)
        } else {
            Self::Text(pattern)
        }
    }

    fn matches(&self, response: &str) -> bool {
        match self {
            Self::Status(class, subject, detail) => status_codes(response)
                .any(|(c, s, d)| (c, s) == (*class, *subject) && detail.is_none_or(|x| x == d)),
            // `550-5.1.1`, but not a part of `4.4.550` or `1550`.
            Self::Reply(code) => response
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                .any(|token| token == *code),
            Self::Text(text) => {
                let response = response.to_lowercase();
                // An address may contain any word.
                let response = if text.contains('@') {
                    collapse(&response)
                } else {
                    without_addresses(&response)
                };
                response.contains(&text.to_lowercase())
            }
        }
    }
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What happens to the recipient of a message that finally failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Suppress; `None` as time: for ever.
    Suppress {
        ttl_secs: Option<u64>,
    },
    /// Suppress after `failures` that matched the rule.
    SuppressAfter {
        failures: u32,
        ttl_secs: Option<u64>,
    },
    /// Suppress after `failures` unclear ones.
    Count {
        failures: u32,
        ttl_secs: Option<u64>,
    },
    Nothing,
}

#[derive(Debug, Clone)]
pub struct Decision<'a> {
    /// The rule that decided; `None`: Iris itself.
    pub rule: Option<&'a BounceRule>,
    pub verdict: Verdict,
    /// Whose fault Iris thinks it is.
    fault: BounceFault,
}

/// The first enabled rule whose pattern matches the answer.
#[must_use]
pub fn first_match<'a>(rules: &'a [BounceRule], response: &str) -> Option<&'a BounceRule> {
    rules
        .iter()
        .find(|r| r.settings.enabled && Pattern::of(&r.settings.pattern).matches(response))
}

/// Decide by the server's answer. `expired`: the message waited too long; this alone is no
/// proof that the address is bad, whatever the last answer was.
#[must_use]
pub fn decide<'a>(
    rules: &'a [BounceRule],
    settings: &GlobalSettings,
    response: &str,
    expired: bool,
) -> Decision<'a> {
    let default_ttl = u64::try_from(settings.suppression_ttl_secs)
        .ok()
        .filter(|&secs| secs > 0);
    let count = match u32::try_from(settings.soft_bounce_threshold) {
        Ok(failures) if failures > 0 => Verdict::Count {
            failures,
            ttl_secs: default_ttl,
        },
        _ => Verdict::Nothing,
    };
    let fault = match bounce_fault(response) {
        BounceFault::Recipient if expired => BounceFault::Unclear,
        fault => fault,
    };
    // A rule that only gives a cause has no effect of its own.
    let rule = first_match(rules, response).filter(|r| r.settings.action != RuleAction::Assign);
    let verdict = match rule.map(|r| &r.settings) {
        Some(r) if r.action == RuleAction::Suppress => {
            let ttl_secs = r.suppress_ttl.map(u64::from).or(default_ttl);
            if r.min_attempts > 1 {
                Verdict::SuppressAfter {
                    failures: r.min_attempts,
                    ttl_secs,
                }
            } else {
                Verdict::Suppress { ttl_secs }
            }
        }
        Some(r) if r.action == RuleAction::Soft => count,
        Some(_) => Verdict::Nothing,
        None => match fault {
            BounceFault::Recipient if settings.auto_suppress_hard_bounces => Verdict::Suppress {
                ttl_secs: default_ttl,
            },
            BounceFault::Unclear => count,
            BounceFault::Recipient | BounceFault::Sender => Verdict::Nothing,
        },
    };
    Decision {
        rule,
        verdict,
        fault,
    }
}

impl Decision<'_> {
    /// What happens and why, for people.
    #[must_use]
    pub fn explanation(&self) -> String {
        let until =
            |ttl: Option<u64>| ttl.map_or("for ever".to_string(), |t| format!("for {}", span(t)));
        let what = match self.verdict {
            Verdict::Suppress { ttl_secs } => {
                format!("The address is suppressed at once, {}.", until(ttl_secs))
            }
            Verdict::SuppressAfter { failures, ttl_secs } => format!(
                "The address is suppressed {} after {failures} such failures without a delivery in between.",
                until(ttl_secs)
            ),
            Verdict::Count { failures, ttl_secs } => format!(
                "Counted as an unclear failure. After {failures} of them without a delivery in between, the address is suppressed {}.",
                until(ttl_secs)
            ),
            Verdict::Nothing => "The address is not suppressed.".to_string(),
        };
        let why = match (self.rule, self.fault) {
            (Some(rule), _) => format!("Rule {} decides.", rule.position),
            (None, BounceFault::Recipient) if self.verdict == Verdict::Nothing => {
                "The address is bad, but Global settings say not to suppress for that.".into()
            }
            (None, BounceFault::Recipient) => "No rule matches. The address is bad.".into(),
            (None, BounceFault::Sender) => {
                "No rule matches. The receiver objects to the sender, not to the address.".into()
            }
            (None, BounceFault::Unclear) => {
                "No rule matches, and the answer does not say that the address is bad.".to_string()
            }
        };
        format!("{why} {what}")
    }
}

/// `30 days`, `2 hours`: the largest unit that needs no rounding.
pub(crate) fn span(secs: u64) -> String {
    let (n, unit) = [(86_400, "day"), (3_600, "hour"), (60, "minute")]
        .into_iter()
        .find(|(size, _)| secs.is_multiple_of(*size))
        .map_or((secs, "second"), |(size, unit)| (secs / size, unit));
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

#[async_trait]
pub trait BounceRuleRepository: Send + Sync {
    /// In the order in which they decide.
    async fn list(&self) -> DomainResult<Vec<BounceRule>>;
    /// Adds it as the last one.
    async fn create(&self, new: BounceRuleSettings) -> DomainResult<BounceRule>;
    /// What a changed pattern or action had counted before starts over.
    /// Conflict if the rule is not as `old` any more.
    async fn update(
        &self,
        id: Uuid,
        old: &BounceRuleSettings,
        new: BounceRuleSettings,
    ) -> DomainResult<BounceRule>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
    /// Conflict unless `ids` are exactly the rules there are.
    async fn reorder(&self, ids: &[Uuid]) -> DomainResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(pattern: &str, action: RuleAction) -> BounceRuleSettings {
        BounceRuleSettings {
            pattern: pattern.into(),
            note: String::new(),
            action,
            min_attempts: 1,
            suppress_ttl: None,
            enabled: true,
            cause: None,
        }
    }

    fn rules(all: Vec<BounceRuleSettings>) -> Vec<BounceRule> {
        (1..)
            .zip(all)
            .map(|(position, settings)| BounceRule {
                id: Uuid::nil(),
                position,
                settings,
            })
            .collect()
    }

    #[test]
    fn patterns_match_codes_as_codes_and_words_as_words() {
        let full = "552-5.2.2 The email account is\r\n over  QUOTA";
        for (pattern, response, wanted) in [
            ("5.2.2", full, true),
            ("5.2.*", full, true),
            ("5.2.1", full, false),
            ("5.2.2", "550 host 15.2.2.7 or 5.2.20", false),
            ("552", full, true),
            ("552", "550 id 1552 at 1.552.3.4 x552", false),
            ("account is over quota", full, true),
            ("spam", "550 <spam@x.test> unknown", false),
            ("spam@x", "550 <Spam@x.test> unknown", true),
            ("5.2", "550 5.2.2 full", true),
        ] {
            assert_eq!(
                Pattern::of(pattern).matches(response),
                wanted,
                "{pattern}: {response}"
            );
        }
    }

    #[test]
    fn unusable_rules_are_refused() {
        let ok = |r: BounceRuleSettings| r.checked().is_ok();
        for pattern in ["5.2.2", "5.7.*", "421", " mailbox  full "] {
            assert!(ok(rule(pattern, RuleAction::Soft)), "{pattern}");
        }
        for pattern in [
            "", "ab", "  a  ", "5.*", "*.*.*", "5.*.1", "2.0.0", "250", "a\u{0}bc",
        ] {
            assert!(!ok(rule(pattern, RuleAction::Soft)), "{pattern}");
        }
        assert!(!ok(rule(&"x".repeat(201), RuleAction::Soft)));
        let base = || rule("full", RuleAction::Suppress);
        assert!(!ok(BounceRuleSettings {
            min_attempts: 0,
            ..base()
        }));
        assert!(!ok(BounceRuleSettings {
            min_attempts: 101,
            ..base()
        }));
        assert!(!ok(BounceRuleSettings {
            suppress_ttl: Some(59),
            ..base()
        }));
        assert!(!ok(BounceRuleSettings {
            note: "x".repeat(201),
            ..base()
        }));
        assert_eq!(
            rule(" mailbox  full ", RuleAction::Soft)
                .checked()
                .unwrap()
                .pattern,
            "mailbox full"
        );
    }

    #[test]
    fn the_first_enabled_rule_that_matches_decides() {
        let settings = GlobalSettings::default();
        let off = BounceRuleSettings {
            enabled: false,
            ..rule("5.2.2", RuleAction::Suppress)
        };
        let all = rules(vec![
            off,
            rule("5.7.*", RuleAction::Suppress),
            BounceRuleSettings {
                min_attempts: 3,
                suppress_ttl: Some(3_600),
                ..rule("full", RuleAction::Suppress)
            },
            rule("5.2.2", RuleAction::Ignore),
            rule("unknown", RuleAction::Ignore),
        ]);
        let position = |text: &str| {
            let d = decide(&all, &settings, text, false);
            (d.rule.map(|r| r.position), d.verdict)
        };
        let after = Verdict::SuppressAfter {
            failures: 3,
            ttl_secs: Some(3_600),
        };
        assert_eq!(position("552 5.2.2 full"), (Some(3), after));
        assert_eq!(position("552 5.2.2 quota"), (Some(4), Verdict::Nothing));
        assert_eq!(
            position("550 5.1.1 user unknown"),
            (Some(5), Verdict::Nothing)
        );
        let (by, verdict) = position("550 5.7.1 blocked");
        assert!(by == Some(2) && matches!(verdict, Verdict::Suppress { .. }));
        assert_eq!(position("550 5.1.1 no such user").0, None);
    }

    #[test]
    fn a_rule_suppresses_even_if_iris_itself_must_not() {
        let settings = GlobalSettings {
            auto_suppress_hard_bounces: false,
            soft_bounce_threshold: 0,
            suppression_ttl_secs: 0,
            ..GlobalSettings::default()
        };
        let text = "550 5.1.1 user unknown";
        assert_eq!(
            decide(&[], &settings, text, false).verdict,
            Verdict::Nothing
        );
        let all = rules(vec![rule("5.1.1", RuleAction::Suppress)]);
        // Also for a message that waited too long: the operator said so.
        for expired in [false, true] {
            let verdict = decide(&all, &settings, text, expired).verdict;
            assert_eq!(verdict, Verdict::Suppress { ttl_secs: None });
        }
        let soft = rules(vec![rule("5.1.1", RuleAction::Soft)]);
        assert_eq!(
            decide(&soft, &settings, text, false).verdict,
            Verdict::Nothing
        );
    }

    #[test]
    fn explanations_say_who_decides_and_what_happens() {
        let settings = GlobalSettings {
            suppression_ttl_secs: 2_592_000,
            soft_bounce_threshold: 5,
            auto_suppress_hard_bounces: true,
            ..GlobalSettings::default()
        };
        let say =
            |all: &[BounceRule], text: &str| decide(all, &settings, text, false).explanation();
        assert_eq!(
            say(&[], "550 5.1.1 user unknown"),
            "No rule matches. The address is bad. The address is suppressed at once, for 30 days."
        );
        assert!(say(&[], "550 5.7.1 spam").ends_with("The address is not suppressed."));
        assert!(say(&[], "552 5.2.2 full").contains("After 5 of them"));
        let all = rules(vec![BounceRuleSettings {
            min_attempts: 3,
            suppress_ttl: Some(3_600),
            ..rule("full", RuleAction::Suppress)
        }]);
        assert_eq!(
            say(&all, "552 5.2.2 full"),
            "Rule 1 decides. The address is suppressed for 1 hour after 3 such failures without a delivery in between."
        );
    }
}
