//! Warm-up of a sending address: a plan of daily numbers, and when to move on or stop
//! (spec 016).

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::analytics::Counts;
use crate::{DomainError, DomainResult};

pub const MAX_PLAN_DAYS: usize = 90;
pub const MAX_PER_DAY: i32 = 100_000_000;
/// A rate of fewer messages than this never stops a warm-up.
pub const MIN_MESSAGES: i64 = 100;
/// A single complaint says nothing, however few messages there were.
const MIN_COMPLAINTS: i64 = 2;
/// How long everything must be good before a warm-up goes on by itself.
pub const GOOD_FOR_HOURS: i64 = 48;
/// What a plan starts with.
const FIRST_DAY: i32 = 50;
const MAX_REASON_CHARS: usize = 300;
/// A day is spread over so many parts.
const BURSTS_PER_DAY: i32 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarmupStatus {
    Draft,
    Active,
    Paused,
    Completed,
}

impl WarmupStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Completed => "completed",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Draft, Self::Active, Self::Paused, Self::Completed]
            .into_iter()
            .find(|s| s.as_str() == text)
    }

    /// Whether it limits mail.
    #[must_use]
    pub fn limits(self) -> bool {
        matches!(self, Self::Active | Self::Paused)
    }
}

/// Rates from which on mail is badly received, each from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RateLimits {
    pub max_bounce_rate: f64,
    pub max_deferral_rate: f64,
    pub max_complaint_rate: f64,
}

impl Default for RateLimits {
    fn default() -> Self {
        Self {
            max_bounce_rate: 0.05,
            max_deferral_rate: 0.2,
            max_complaint_rate: 0.001,
        }
    }
}

/// What an operator decides.
#[derive(Debug, Clone, PartialEq)]
pub struct WarmupSettings {
    pub vmta_id: Uuid,
    pub plan: Vec<i32>,
    pub auto_resume: bool,
    pub limits: RateLimits,
}

impl WarmupSettings {
    /// # Errors
    /// Says what is not allowed.
    pub fn checked(self) -> DomainResult<Self> {
        check_plan(&self.plan)?;
        let l = &self.limits;
        for (name, rate) in [
            ("max_bounce_rate", l.max_bounce_rate),
            ("max_deferral_rate", l.max_deferral_rate),
            ("max_complaint_rate", l.max_complaint_rate),
        ] {
            if !(rate > 0.0 && rate <= 1.0) {
                return Err(DomainError::validation(format!(
                    "{name} must be more than 0 and at most 1"
                )));
            }
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WarmupSchedule {
    pub id: Uuid,
    /// Earlier versions allowed schedules without one.
    pub vmta_id: Option<Uuid>,
    pub vmta_name: Option<String>,
    pub ip: Option<String>,
    /// The address that the days so far belong to. `None` before the start.
    #[serde(skip)]
    pub warmed_ip: Option<String>,
    /// Messages of each day. Empty for schedules of earlier versions.
    pub plan: Vec<i32>,
    /// Index into the plan.
    pub stage: i32,
    /// Start of the current day.
    pub stage_since: Option<DateTime<Utc>>,
    pub status: WarmupStatus,
    pub pause_reason: Option<String>,
    /// Paused by Iris because of bad signals, not by a person.
    pub paused_by_iris: bool,
    pub auto_resume: bool,
    #[serde(flatten)]
    pub limits: RateLimits,
    /// What happened before was accepted when a person resumed.
    #[serde(skip)]
    pub signals_since: Option<DateTime<Utc>>,
    /// While paused: since when nothing is bad.
    pub good_since: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub updated_at: DateTime<Utc>,
}

impl WarmupSchedule {
    /// The number of the current day, if there is a plan.
    #[must_use]
    pub fn daily_limit(&self) -> Option<i32> {
        self.plan.get(usize::try_from(self.stage).ok()?).copied()
    }
}

/// # Errors
/// Says what is wrong with the plan.
pub fn check_plan(plan: &[i32]) -> DomainResult<()> {
    let problem = if plan.is_empty() || plan.len() > MAX_PLAN_DAYS {
        format!("a plan has 1 to {MAX_PLAN_DAYS} days")
    } else if plan.iter().any(|n| !(1..=MAX_PER_DAY).contains(n)) {
        format!("each day of a plan has 1 to {MAX_PER_DAY} messages")
    } else if plan.windows(2).any(|w| w[1] < w[0]) {
        "a day of a plan cannot have fewer messages than the day before".into()
    } else {
        return Ok(());
    };
    Err(DomainError::validation(problem))
}

/// A plan that grows by the same factor every day and ends with `target`.
///
/// # Errors
/// If the target or the number of days is out of range.
pub fn propose_plan(target: i32, days: usize) -> DomainResult<Vec<i32>> {
    check_plan(&[target])?;
    if !(1..=MAX_PLAN_DAYS).contains(&days) {
        return Err(DomainError::validation(format!(
            "days must be from 1 to {MAX_PLAN_DAYS}"
        )));
    }
    let first = f64::from(FIRST_DAY.min(target));
    let last = f64::from(target);
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let plan = (0..days)
        .map(|day| {
            if day + 1 == days {
                return target;
            }
            let part = day as f64 / (days - 1) as f64;
            rounded(first * (last / first).powf(part)).min(target)
        })
        .collect();
    Ok(plan)
}

/// To two digits, which is precise enough for a plan and easier to read.
#[allow(clippy::cast_possible_truncation)]
fn rounded(n: f64) -> i32 {
    let unit = 10f64.powf((n.log10().floor() - 1.0).max(0.0));
    ((n / unit).round() * unit) as i32
}

/// The limit for the KumoMTA of one node, in its notation. Never more than `daily`
/// in 24 hours over all nodes, except that each node may send one message a day.
#[must_use]
pub fn node_limit(daily: i32, nodes: usize) -> String {
    let nodes = i32::try_from(nodes.max(1)).unwrap_or(i32::MAX);
    let own = (daily / nodes).max(1);
    let burst = (own / BURSTS_PER_DAY).max(1);
    // After a quiet time, `burst` messages can go out in addition to the rate.
    let rate = (own - burst).max(1);
    format!("{rate}/day,max_burst={burst}")
}

/// What is known about mail that went through an address.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signals {
    /// Blocklists that have the address, and since when.
    pub listed: Vec<(String, DateTime<Utc>)>,
    pub counts: Counts,
    pub deferrals_known: bool,
    pub complaints_known: bool,
}

/// A rate that says something, its limit, and of how many messages it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    pub what: &'static str,
    pub rate: f64,
    pub limit: f64,
    pub of: i64,
}

impl Measured {
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{} of {} {}; the limit is {}.",
            percent(self.rate),
            self.of,
            self.what,
            percent(self.limit)
        )
    }
}

/// Without digits that say nothing.
fn percent(rate: f64) -> String {
    let text = format!("{:.2}", rate * 100.0);
    format!("{}%", text.trim_end_matches('0').trim_end_matches('.'))
}

impl Signals {
    /// The rates that are based on enough messages.
    #[must_use]
    pub fn measured(&self, limits: &RateLimits) -> Vec<Measured> {
        let c = &self.counts;
        let rates = c.rates(self.deferrals_known, self.complaints_known);
        let single = c.complained > 0 && c.complained < MIN_COMPLAINTS;
        [
            (
                "messages bounced or expired",
                rates.delivery_rate.map(|delivered| 1.0 - delivered),
                limits.max_bounce_rate,
                c.delivered + c.bounced + c.expired,
            ),
            (
                "attempts were deferred",
                rates.deferral_rate,
                limits.max_deferral_rate,
                c.deferred + c.attempts_since,
            ),
            (
                "delivered messages brought complaints",
                rates.complaint_rate.filter(|_| !single),
                limits.max_complaint_rate,
                c.delivered,
            ),
        ]
        .into_iter()
        .filter(|(_, _, _, of)| *of >= MIN_MESSAGES)
        .filter_map(|(what, rate, limit, of)| {
            Some(Measured {
                what,
                rate: rate?,
                limit,
                of,
            })
        })
        .collect()
    }

    /// Why the address should send less. `None` if nothing is known to be bad.
    #[must_use]
    pub fn problem(
        &self,
        limits: &RateLimits,
        listed_after: Option<DateTime<Utc>>,
    ) -> Option<String> {
        let lists: Vec<&str> = self
            .listed
            .iter()
            .filter(|(_, since)| listed_after.is_none_or(|after| *since > after))
            .map(|(name, _)| name.as_str())
            .collect();
        let listed = (!lists.is_empty()).then(|| format!("It is on {}.", lists.join(", ")));
        let rates = self.measured(limits);
        let over = rates
            .iter()
            .filter(|m| m.rate > m.limit)
            .map(Measured::text);
        let text = listed.into_iter().chain(over).collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then(|| text.chars().take(MAX_REASON_CHARS).collect())
    }
}

/// Something that happened to a schedule.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WarmupEvent {
    pub at: DateTime<Utc>,
    /// `created`, `changed`, `started`, `next_day`, `paused`, `resumed` or `completed`.
    pub kind: String,
    pub stage: i32,
    pub daily_limit: Option<i32>,
    /// `None`: Iris itself.
    pub actor: Option<String>,
    pub detail: String,
}

/// What is to be stored about a schedule.
#[derive(Debug, Clone, PartialEq)]
pub struct WarmupStep {
    pub next: WarmupSchedule,
    /// Kind and detail. `None` if there is nothing to tell.
    pub event: Option<(&'static str, String)>,
}

/// What follows from the time and the signals. `applied`: the published configuration
/// has this warm-up. `None`: nothing changes.
#[must_use]
pub fn next_step(
    now: &WarmupSchedule,
    signals: &Signals,
    applied: bool,
    at: DateTime<Utc>,
) -> Option<WarmupStep> {
    if now.status.limits() && now.warmed_ip != now.ip {
        return Some(other_address(now, at));
    }
    match now.status {
        WarmupStatus::Active => active(now, signals, applied, at),
        WarmupStatus::Paused if now.paused_by_iris => paused(now, signals, at),
        _ => None,
    }
}

/// The days of the old address say nothing about the new one.
fn other_address(now: &WarmupSchedule, at: DateTime<Utc>) -> WarmupStep {
    let by_iris = now.paused_by_iris;
    WarmupStep {
        next: WarmupSchedule {
            status: if by_iris {
                WarmupStatus::Active
            } else {
                now.status
            },
            stage: 0,
            stage_since: None,
            warmed_ip: now.ip.clone(),
            pause_reason: None,
            paused_by_iris: false,
            good_since: None,
            signals_since: Some(at),
            ..now.clone()
        },
        event: Some((
            "changed",
            "The VMTA has another address, so it begins with day 1.".into(),
        )),
    }
}

fn quiet(next: WarmupSchedule) -> Option<WarmupStep> {
    Some(WarmupStep { next, event: None })
}

fn active(
    now: &WarmupSchedule,
    signals: &Signals,
    applied: bool,
    at: DateTime<Utc>,
) -> Option<WarmupStep> {
    // The first day begins when the limit is in force. Until then, there is nothing to pause.
    if !applied {
        return now.stage_since.and_then(|_| {
            quiet(WarmupSchedule {
                stage_since: None,
                ..now.clone()
            })
        });
    }
    if let Some(reason) = signals.problem(&now.limits, now.signals_since) {
        let back = (now.stage - 1).max(0);
        let detail = if back < now.stage {
            format!("{reason} Back to day {}.", back + 1)
        } else {
            reason.clone()
        };
        return Some(WarmupStep {
            next: WarmupSchedule {
                status: WarmupStatus::Paused,
                stage: back,
                stage_since: Some(at),
                pause_reason: Some(reason),
                paused_by_iris: true,
                good_since: None,
                ..now.clone()
            },
            event: Some(("paused", detail)),
        });
    }
    let Some(since) = now.stage_since else {
        return quiet(WarmupSchedule {
            stage_since: Some(at),
            ..now.clone()
        });
    };
    let day = Duration::days(1);
    if at - since < day {
        return None;
    }
    // Days do not get longer with every check. But after a standstill no day is skipped.
    let began = if at - since < day * 2 {
        since + day
    } else {
        at
    };
    let stage = now.stage + 1;
    if usize::try_from(stage).unwrap_or(usize::MAX) >= now.plan.len() {
        return Some(WarmupStep {
            next: WarmupSchedule {
                status: WarmupStatus::Completed,
                ..now.clone()
            },
            event: Some((
                "completed",
                "The plan is done; there is no limit now.".into(),
            )),
        });
    }
    Some(WarmupStep {
        next: WarmupSchedule {
            stage,
            stage_since: Some(began),
            ..now.clone()
        },
        event: Some(("next_day", String::new())),
    })
}

fn paused(now: &WarmupSchedule, signals: &Signals, at: DateTime<Utc>) -> Option<WarmupStep> {
    if signals.problem(&now.limits, None).is_some() {
        return now.good_since.and_then(|_| {
            quiet(WarmupSchedule {
                good_since: None,
                ..now.clone()
            })
        });
    }
    let Some(good) = now.good_since else {
        return quiet(WarmupSchedule {
            good_since: Some(at),
            ..now.clone()
        });
    };
    if !now.auto_resume || at - good < Duration::hours(GOOD_FOR_HOURS) {
        return None;
    }
    Some(WarmupStep {
        next: resumed(now, None, at),
        event: Some((
            "resumed",
            format!("Nothing was bad for {GOOD_FOR_HOURS} hours."),
        )),
    })
}

/// It goes on with the current day. `accepted`: what happened before then does not stop
/// it again.
#[must_use]
pub fn resumed(
    now: &WarmupSchedule,
    accepted: Option<DateTime<Utc>>,
    at: DateTime<Utc>,
) -> WarmupSchedule {
    WarmupSchedule {
        status: WarmupStatus::Active,
        stage_since: now.stage_since.map(|_| at),
        pause_reason: None,
        paused_by_iris: false,
        good_since: None,
        signals_since: accepted,
        ..now.clone()
    }
}

/// From when on mail counts for `schedule`. Statistics have full hours, so the hour in
/// which a person resumed does not count.
#[must_use]
pub fn signals_from(schedule: Option<&WarmupSchedule>, at: DateTime<Utc>) -> DateTime<Utc> {
    let day = at - Duration::days(1);
    let resumed = schedule
        .filter(|s| s.status == WarmupStatus::Active)
        .and_then(|s| s.signals_since)
        .map(|since| {
            let hour = since.timestamp().div_euclid(3_600) + 1;
            DateTime::from_timestamp(hour * 3_600, 0).unwrap_or(since)
        });
    resumed.map_or(day, |r| r.max(day))
}

/// Schedules and what happened to them.
#[async_trait]
pub trait WarmupRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<WarmupSchedule>>;
    async fn get(&self, id: Uuid) -> DomainResult<Option<WarmupSchedule>>;
    /// A conflict if the VMTA has one that is not completed.
    async fn create(&self, new: &WarmupSettings, actor: &str) -> DomainResult<WarmupSchedule>;
    /// A conflict if `before` is not the current state any more.
    async fn change(
        &self,
        before: &WarmupSchedule,
        new: &WarmupSettings,
        actor: &str,
    ) -> DomainResult<WarmupSchedule>;
    /// Stores `step` and returns its revision if `before` is still current.
    async fn advance(
        &self,
        before: &WarmupSchedule,
        step: &WarmupStep,
        actor: Option<&str>,
    ) -> DomainResult<Option<DateTime<Utc>>>;
    /// With a revision, delete only the schedule and assignment the caller read.
    async fn delete(
        &self,
        id: Uuid,
        revision: Option<DateTime<Utc>>,
        vmta_id: Option<Uuid>,
    ) -> DomainResult<()>;
    /// Newest first.
    async fn events(&self, id: Uuid, limit: i64) -> DomainResult<Vec<WarmupEvent>>;
}

/// Tells the KumoMTA of every node the current limits.
#[async_trait]
pub trait WarmupLimits: Send + Sync {
    /// For one address of a VMTA. `None`: no limit.
    async fn set(&self, vmta_id: Uuid, ip: &str, limit: Option<&str>) -> DomainResult<()>;
}

#[cfg(test)]
#[path = "warmup_tests.rs"]
mod tests;
