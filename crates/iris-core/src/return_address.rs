//! Signed return addresses for the whole cluster (spec 026).

use async_trait::async_trait;

use crate::{is_valid_domain, DomainError, DomainResult};

/// Stands for the From domain of a message.
pub const PLACEHOLDER: &str = "{domain}";

/// Hex characters of the signature in addresses signed with the secret of the cluster.
pub const SIGNATURE_LEN: u8 = 16;

/// The secret with which all nodes sign, encrypted.
#[async_trait]
pub trait ReturnAddressSecretRepository: Send + Sync {
    /// `None` until it is needed for the first time.
    async fn get(&self) -> DomainResult<Option<String>>;
    /// Stores `candidate` unless there is one already, and returns the one that is valid.
    async fn get_or_insert(&self, candidate: &str) -> DomainResult<String>;
}

/// Whether the bounce domain depends on the From domain.
#[must_use]
pub fn is_pattern(bounce_domain: &str) -> bool {
    bounce_domain.contains(PLACEHOLDER)
}

/// The bounce domain for mail from `domain`. `None` if that is not a domain name.
#[must_use]
pub fn expand(pattern: &str, domain: &str) -> Option<String> {
    let bounce = pattern.replace(PLACEHOLDER, domain).to_lowercase();
    is_valid_domain(&bounce).then_some(bounce)
}

/// The bounce domain as it is stored: empty, a domain, or a pattern.
///
/// # Errors
/// A validation error that says what is wrong.
pub fn normalize_bounce_domain(value: &str) -> DomainResult<String> {
    let value = value.trim().trim_end_matches('.').to_lowercase();
    if value.is_empty() {
        return Ok(value);
    }
    if !is_pattern(&value) {
        return if is_valid_domain(&value) {
            Ok(value)
        } else {
            Err(DomainError::validation(
                "bounce_domain must be empty, a valid domain, or a pattern such as bounce.{domain}",
            ))
        };
    }
    // As one label, so that nothing can be attached to it.
    let labels: Vec<&str> = value.split('.').collect();
    let whole = labels.iter().filter(|l| **l == PLACEHOLDER).count();
    let valid = whole == 1
        && value.matches(PLACEHOLDER).count() == 1
        && labels.len() > 1
        && expand(&value, "example.com").is_some();
    if valid {
        Ok(value)
    } else {
        Err(DomainError::validation(
            "bounce_domain must have {domain} once, with more in front of it, \
             such as bounce.{domain}",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_and_patterns_are_normalized() {
        for (given, stored) in [
            ("", ""),
            (" Bounce.Example.COM. ", "bounce.example.com"),
            ("bounce.{domain}", "bounce.{domain}"),
            (" Bounce.Kumo2.{Domain} ", "bounce.kumo2.{domain}"),
            (
                "{domain}.bounces.example.net",
                "{domain}.bounces.example.net",
            ),
        ] {
            assert_eq!(normalize_bounce_domain(given).unwrap(), stored, "{given}");
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for given in [
            "{domain}",
            "bounce{domain}",
            "bounce.{domain}.{domain}",
            "bounce-{domain}.x{domain}",
            "bounce..{domain}",
            "bounce.{sender}",
            "bounce.{domain}'] = 1 --",
            "not a domain",
            "bounces@example.com",
        ] {
            assert!(normalize_bounce_domain(given).is_err(), "{given}");
        }
    }

    #[test]
    fn a_result_that_is_too_long_is_left_out() {
        assert_eq!(
            expand("bounce.{domain}", "Cars.BG").as_deref(),
            Some("bounce.cars.bg")
        );
        let long = vec!["a".repeat(60); 4].join(".") + ".example";
        assert!(is_valid_domain(&long));
        assert_eq!(expand("bounce.{domain}", &long), None);
    }
}
