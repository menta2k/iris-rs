//! Finding messages by how they were handled (spec 041).

use crate::error::{DomainError, DomainResult};

/// The most attempts that can be asked for.
const MAX_ATTEMPTS: i32 = 100_000;

/// An SMTP code (`421`) or all codes of a class (`4xx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeFilter {
    Code(i16),
    Class(i16),
}

impl CodeFilter {
    /// # Errors
    /// For anything but a code between 200 and 599 or a class `2xx` to `5xx`.
    pub fn parse(text: &str) -> DomainResult<Self> {
        let text = text.trim().to_ascii_lowercase();
        let refused =
            || DomainError::validation("response_code is a code like 421 or a class like 4xx");
        if let Some(class) = text.strip_suffix("xx") {
            return class
                .parse()
                .ok()
                .filter(|c| (2..=5).contains(c))
                .map(Self::Class)
                .ok_or_else(refused);
        }
        text.parse()
            .ok()
            .filter(|c| (200..600).contains(c))
            .map(Self::Code)
            .ok_or_else(refused)
    }

    /// The first and the last code that match.
    #[must_use]
    pub fn range(self) -> (i16, i16) {
        match self {
            Self::Code(code) => (code, code),
            Self::Class(class) => (class * 100, class * 100 + 99),
        }
    }
}

/// What a message must match besides recipient, sender and id. Facts that are noted
/// only since spec 041 match no older message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageFilters {
    /// The SMTP login.
    pub submitted_by: Option<String>,
    /// The listener, as `address:port`.
    pub submitted_via: Option<String>,
    /// The address an attempt left from.
    pub source_address: Option<String>,
    pub vmta: Option<String>,
    pub group: Option<String>,
    /// Key of a [`crate::Provider`].
    pub provider: Option<String>,
    /// KumoMTA's id of the node.
    pub node: Option<String>,
    pub response_code: Option<CodeFilter>,
    pub attempts_min: Option<i32>,
    pub attempts_max: Option<i32>,
    pub config_version: Option<i64>,
}

fn trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && !v.contains('\0'))
}

impl MessageFilters {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether a filter is on a fact that only newer messages have.
    #[must_use]
    pub fn needs_facts(&self) -> bool {
        self.submitted_by.is_some()
            || self.submitted_via.is_some()
            || self.source_address.is_some()
            || self.group.is_some()
            || self.response_code.is_some()
            || self.config_version.is_some()
    }

    /// # Errors
    /// Names the filter that cannot be right.
    pub fn checked(self) -> DomainResult<Self> {
        let source_address = match trimmed(self.source_address) {
            Some(text) => Some(
                text.parse::<std::net::IpAddr>()
                    .map_err(|_| DomainError::validation("source_address is not an IP address"))?
                    .to_string(),
            ),
            None => None,
        };
        let attempts = |value: Option<i32>, name: &str| match value {
            Some(n) if !(1..=MAX_ATTEMPTS).contains(&n) => Err(DomainError::validation(format!(
                "{name} is a number from 1 to {MAX_ATTEMPTS}"
            ))),
            other => Ok(other),
        };
        let attempts_min = attempts(self.attempts_min, "attempts_min")?;
        let attempts_max = attempts(self.attempts_max, "attempts_max")?;
        if matches!((attempts_min, attempts_max), (Some(min), Some(max)) if min > max) {
            return Err(DomainError::validation(
                "attempts_min must not be above attempts_max",
            ));
        }
        if self.config_version.is_some_and(|v| v < 1) {
            return Err(DomainError::validation(
                "config_version is the number of a configuration version",
            ));
        }
        Ok(Self {
            submitted_by: trimmed(self.submitted_by),
            submitted_via: trimmed(self.submitted_via),
            source_address,
            vmta: trimmed(self.vmta),
            group: trimmed(self.group),
            provider: trimmed(self.provider),
            node: trimmed(self.node),
            attempts_min,
            attempts_max,
            ..self
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_or_a_class() {
        assert_eq!(CodeFilter::parse(" 421 ").unwrap(), CodeFilter::Code(421));
        assert_eq!(CodeFilter::parse("4XX").unwrap(), CodeFilter::Class(4));
        assert_eq!(CodeFilter::Class(4).range(), (400, 499));
        assert_eq!(CodeFilter::Code(550).range(), (550, 550));
        for wrong in ["", "42", "199", "600", "6xx", "1xx", "4x", "abc", "-421"] {
            assert!(CodeFilter::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn empty_filters_are_no_filters() {
        let filters = MessageFilters {
            submitted_by: Some("  ".into()),
            vmta: Some(String::new()),
            ..Default::default()
        }
        .checked()
        .unwrap();
        assert!(filters.is_empty());
    }

    #[test]
    fn an_address_is_written_one_way() {
        let filters = MessageFilters {
            source_address: Some(" 2001:DB8::1 ".into()),
            ..Default::default()
        }
        .checked()
        .unwrap();
        assert_eq!(filters.source_address.as_deref(), Some("2001:db8::1"));
        assert!(filters.needs_facts());
    }

    #[test]
    fn what_cannot_be_right_is_refused() {
        let wrong = [
            MessageFilters {
                source_address: Some("mail.example.com".into()),
                ..Default::default()
            },
            MessageFilters {
                attempts_min: Some(0),
                ..Default::default()
            },
            MessageFilters {
                attempts_min: Some(5),
                attempts_max: Some(2),
                ..Default::default()
            },
            MessageFilters {
                config_version: Some(0),
                ..Default::default()
            },
        ];
        for filters in wrong {
            assert!(filters.clone().checked().is_err(), "{filters:?}");
        }
    }

    #[test]
    fn older_facts_need_no_notice() {
        let filters = MessageFilters {
            vmta: Some("vmta-1".into()),
            node: Some("n".into()),
            provider: Some("gmail".into()),
            attempts_min: Some(3),
            ..Default::default()
        };
        assert!(!filters.needs_facts());
    }
}
