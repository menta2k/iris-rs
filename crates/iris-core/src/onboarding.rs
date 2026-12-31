//! The guided setup of a sending domain (spec 038): what the operator chose and what the
//! wizard itself made. The state of the steps is in [`crate::onboarding_steps`].

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::domain_name::is_valid_domain;
use crate::error::{DomainError, DomainResult};

/// Steps that may be left out on purpose.
pub const SKIPPABLE: [&str; 2] = ["dmarc", "bounce_domain"];
/// Tests of one domain within an hour.
pub const TESTS_PER_HOUR: i64 = 5;
/// The header that carries the token of a test message.
pub const TEST_HEADER: &str = "X-Iris-Onboarding";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingState {
    InProgress,
    Active,
    Abandoned,
}

impl OnboardingState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InProgress => "in_progress",
            Self::Active => "active",
            Self::Abandoned => "abandoned",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        [Self::InProgress, Self::Active, Self::Abandoned]
            .into_iter()
            .find(|state| state.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Onboarding {
    pub domain: String,
    pub state: OnboardingState,
    pub pool: Option<String>,
    pub listeners: Vec<Uuid>,
    pub test_recipient: Option<String>,
    pub skipped: Vec<String>,
    pub created_dkim: bool,
    pub created_rule: Option<Uuid>,
    /// Never told to a client.
    #[serde(skip)]
    pub test_token: String,
    pub started_by: String,
    pub started_at: DateTime<Utc>,
    pub activated_by: Option<String>,
    pub activated_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

/// What an operator may change. `None` leaves a choice as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices {
    pub pool: Option<String>,
    pub listeners: Option<Vec<Uuid>>,
    pub test_recipient: Option<String>,
    pub skipped: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OnboardingTest {
    /// The group that was chosen when it was sent: a test of another group proves nothing.
    pub pool: String,
    pub id: Uuid,
    pub domain: String,
    pub sender: String,
    pub recipient: String,
    pub node: String,
    pub sent_by: String,
    pub sent_at: DateTime<Utc>,
}

/// What the mail log knows about a test message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TestFate {
    /// `delivered`, `deferred`, `bounced`, `expired`, `accepted` (waits for its first
    /// attempt) or `unknown` (nothing logged yet).
    pub status: String,
    pub answer: Option<String>,
    pub cause: Option<String>,
    /// The VMTA it left through.
    pub source: Option<String>,
    pub at: Option<DateTime<Utc>>,
}

impl TestFate {
    #[must_use]
    pub fn delivered(&self) -> bool {
        self.status == "delivered"
    }
}

/// What activation changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Activated {
    pub rule: Option<Uuid>,
    /// Names of the listeners whose list got the domain.
    pub listeners: Vec<String>,
}

/// The domain that was typed: lower case, without a trailing dot, taken out of a URL or
/// an address.
///
/// # Errors
/// If it is not a domain name with at least two labels.
pub fn normalise_domain(typed: &str) -> DomainResult<String> {
    let refused = || DomainError::validation("this is not a domain name, such as example.com");
    let text = typed.trim();
    let text = text.split_once("://").map_or(text, |(_, rest)| rest);
    let text = text.split(['/', '?', '#']).next().unwrap_or_default();
    let text = match text.split('@').collect::<Vec<_>>()[..] {
        [domain] | [_, domain] => domain,
        _ => return Err(refused()),
    };
    let domain = text.trim_end_matches('.').to_ascii_lowercase();
    let numeric = domain
        .split('.')
        .all(|l| l.bytes().all(|b| b.is_ascii_digit()));
    if !is_valid_domain(&domain) || !domain.contains('.') || numeric {
        return Err(refused());
    }
    Ok(domain)
}

#[async_trait]
pub trait OnboardingRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<Onboarding>>;
    async fn get(&self, domain: &str) -> DomainResult<Option<Onboarding>>;
    /// The onboarding of the domain; a new one, or an abandoned one started again, gets
    /// `token`. The flag says whether it was made or started again now.
    async fn start(
        &self,
        domain: &str,
        by: &str,
        token: &str,
        created_dkim: bool,
    ) -> DomainResult<(Onboarding, bool)>;
    async fn choose(&self, domain: &str, choices: Choices) -> DomainResult<Onboarding>;
    /// Makes the rule of the domain for `pool`, switched off, or points the one that the
    /// wizard made to it. Returns the rule's id.
    async fn set_rule(&self, domain: &str, pool: &str) -> DomainResult<Uuid>;
    /// Notes a test that is about to be sent, unless the domain had `limit` tests within
    /// the last hour. Counted and written as one step, so that tests sent at the
    /// same moment cannot pass the limit together.
    async fn reserve_test(
        &self,
        test: NewOnboardingTest<'_>,
        limit: i64,
    ) -> DomainResult<OnboardingTest>;
    async fn tests(&self, domain: &str, limit: i64) -> DomainResult<Vec<OnboardingTest>>;
    /// What the mail log has about the message that `sender` sent after `since`.
    async fn fate(&self, sender: &str, since: DateTime<Utc>) -> DomainResult<TestFate>;
    /// Switches the rule on, puts the domain on the Allowed From list of the chosen
    /// listeners that have such a list, and marks the onboarding active.
    async fn activate(&self, domain: &str, by: &str) -> DomainResult<Activated>;
    /// Marks it abandoned. Removes the rule that the wizard made if `remove_rule`.
    async fn abandon(&self, domain: &str, remove_rule: bool) -> DomainResult<()>;
}

/// A test message that is about to be sent.
#[derive(Debug, Clone, Copy)]
pub struct NewOnboardingTest<'a> {
    pub domain: &'a str,
    pub sender: &'a str,
    pub recipient: &'a str,
    pub node: &'a str,
    pub by: &'a str,
    pub pool: &'a str,
}

/// What the policy holds in place of the token of a test: the policy is readable by
/// everybody who may read the configuration, the token only by Iris.
#[must_use]
pub fn token_hash(token: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
