//! Messages for the policy simulator and saved tests of the policy (spec 019).

use std::net::IpAddr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{DomainError, DomainResult};

const MAX_ADDRESS: usize = 320;
const MAX_HEADERS: usize = 100;
const MAX_HEADER: usize = 1000;
const MAX_NAME: usize = 100;
/// How many tests can be saved.
pub const MAX_TESTS: i64 = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub name: String,
    pub value: String,
}

/// What the scanner is assumed to answer. It is not asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpamResult {
    #[default]
    Clean,
    /// Gets a mark.
    Suspicious,
    Spam,
}

impl SpamResult {
    /// The action and score of rspamd.
    #[must_use]
    pub fn verdict(self) -> (&'static str, f64) {
        match self {
            Self::Clean => ("no action", 0.0),
            Self::Suspicious => ("add header", 8.0),
            Self::Spam => ("reject", 20.0),
        }
    }
}

/// A message that is only described, not sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SimulatedMessage {
    /// Empty for a bounce.
    pub sender: String,
    pub recipient: String,
    pub headers: Vec<Header>,
    /// The server itself if missing.
    pub client_ip: Option<IpAddr>,
    /// `address:port` as in the configuration. The first one if missing.
    pub listener: Option<String>,
    /// The user of an SMTP login that succeeds if the user exists.
    pub login: Option<String>,
    pub spam_result: SpamResult,
}

fn check_text(what: &str, text: &str, max: usize) -> DomainResult<()> {
    if text.len() > max {
        return Err(DomainError::validation(format!(
            "{what} is longer than {max} characters"
        )));
    }
    if text.chars().any(char::is_control) {
        return Err(DomainError::validation(format!(
            "{what} must not contain line breaks or control characters"
        )));
    }
    Ok(())
}

fn check_address(what: &str, address: &str) -> DomainResult<()> {
    check_text(what, address, MAX_ADDRESS)?;
    let valid = address.rsplit_once('@').is_some_and(|(user, domain)| {
        !user.is_empty()
            && !domain.is_empty()
            && !address.contains(|c: char| c.is_whitespace() || "<>,".contains(c))
    });
    if !valid {
        return Err(DomainError::validation(format!(
            "{what} must be an address like name@example.com"
        )));
    }
    Ok(())
}

impl SimulatedMessage {
    /// # Errors
    /// Says what cannot be used.
    pub fn validate(&self) -> DomainResult<()> {
        check_address("the recipient", &self.recipient)?;
        if !self.sender.is_empty() {
            check_address("the sender", &self.sender)?;
        }
        if self.headers.len() > MAX_HEADERS {
            return Err(DomainError::validation(format!(
                "at most {MAX_HEADERS} headers are possible"
            )));
        }
        for header in &self.headers {
            check_text("a header", &header.value, MAX_HEADER)?;
            let name = &header.name;
            let printable = |c: char| c.is_ascii_graphic() && c != ':';
            if name.is_empty() || name.len() > MAX_NAME || !name.chars().all(printable) {
                return Err(DomainError::validation(
                    "the name of a header must have letters, digits or hyphens only",
                ));
            }
        }
        for text in [&self.listener, &self.login].into_iter().flatten() {
            check_text("the listener or login", text, MAX_ADDRESS)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Accepted,
    Refused,
    /// The simulator cannot tell.
    Unknown,
}

/// What a saved test expects. What is missing is not compared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expected {
    pub decision: Decision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPolicyTest {
    pub name: String,
    pub message: SimulatedMessage,
    pub expected: Expected,
}

impl NewPolicyTest {
    /// # Errors
    /// Says what cannot be saved.
    pub fn validate(&self) -> DomainResult<()> {
        if self.name.trim().is_empty() {
            return Err(DomainError::validation("the test needs a name"));
        }
        if self.name.chars().count() > MAX_NAME {
            return Err(DomainError::validation(format!(
                "the name is longer than {MAX_NAME} characters"
            )));
        }
        check_text("the name", &self.name, MAX_NAME * 4)?;
        if self.expected.decision == Decision::Unknown {
            return Err(DomainError::validation(
                "the expected decision must be accepted or refused",
            ));
        }
        for text in [&self.expected.pool, &self.expected.route] {
            check_text(
                "the expected group or route",
                text.as_deref().unwrap_or(""),
                255,
            )?;
        }
        self.message.validate()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyTest {
    pub id: Uuid,
    pub name: String,
    pub message: SimulatedMessage,
    pub expected: Expected,
    pub created_by: String,
    pub updated_at: DateTime<Utc>,
}

#[async_trait]
pub trait PolicyTestRepository: Send + Sync {
    /// By name.
    async fn list(&self) -> DomainResult<Vec<PolicyTest>>;
    async fn create(&self, new: &NewPolicyTest, actor: &str) -> DomainResult<PolicyTest>;
    async fn update(&self, id: Uuid, new: &NewPolicyTest) -> DomainResult<PolicyTest>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> SimulatedMessage {
        SimulatedMessage {
            sender: "a@example.com".into(),
            recipient: "b@example.org".into(),
            ..Default::default()
        }
    }

    #[test]
    fn unusable_messages_are_refused() {
        assert!(message().validate().is_ok());
        let bounce = SimulatedMessage {
            sender: String::new(),
            ..message()
        };
        assert!(bounce.validate().is_ok());
        for recipient in [
            "",
            "b",
            "@example.org",
            "b@",
            "b@x\r\nDATA",
            "b c@x",
            "<b@x>",
        ] {
            let bad = SimulatedMessage {
                recipient: recipient.into(),
                ..message()
            };
            assert!(bad.validate().is_err(), "{recipient}");
        }
        for (name, value) in [("", "x"), ("a:b", "x"), ("a b", "x"), ("A", "x\ny")] {
            let bad = SimulatedMessage {
                headers: vec![Header {
                    name: name.into(),
                    value: value.into(),
                }],
                ..message()
            };
            assert!(bad.validate().is_err(), "{name}: {value}");
        }
        let header = Header {
            name: "A".into(),
            value: "x".into(),
        };
        let many = SimulatedMessage {
            headers: vec![header; 101],
            ..message()
        };
        assert!(many.validate().is_err());
    }

    #[test]
    fn a_test_needs_a_name_and_a_decision() {
        let test = NewPolicyTest {
            name: "x".into(),
            message: message(),
            expected: Expected {
                decision: Decision::Accepted,
                pool: None,
                route: None,
            },
        };
        assert!(test.validate().is_ok());
        for name in [" ".to_string(), "x".repeat(101)] {
            let bad = NewPolicyTest {
                name,
                ..test.clone()
            };
            assert!(bad.validate().is_err());
        }
        let unknown = NewPolicyTest {
            expected: Expected {
                decision: Decision::Unknown,
                ..test.expected.clone()
            },
            ..test
        };
        assert!(unknown.validate().is_err());
    }
}
