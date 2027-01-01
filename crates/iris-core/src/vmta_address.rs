//! The address a VMTA sends from.
//!
//! KumoMTA takes exactly one IP address. With anything else, such as a mask (`/25`) or a
//! port, it refuses every group that contains the VMTA: mail for those groups is put off
//! at submission and waiting mail cannot be sent.

use std::net::IpAddr;

use crate::{DomainError, DomainResult};

/// One IPv4 or IPv6 address, and nothing else.
#[must_use]
pub fn is_single_ip(address: &str) -> bool {
    address.parse::<IpAddr>().is_ok()
}

/// # Errors
/// Says what to enter when the address is not a single IP address.
pub fn check(address: &str) -> DomainResult<()> {
    if is_single_ip(address) {
        return Ok(());
    }
    Err(DomainError::validation(format!(
        "IP address: \"{}\" is not a single IP address; enter one address without a mask or \
         port, such as 203.0.113.5",
        shown(address)
    )))
}

/// For the list of what blocks an Apply.
#[must_use]
pub fn problem(vmta: &str, address: &str) -> String {
    format!(
        "VMTA {}: the IP address \"{}\" is not a single IP address (no mask, no port). \
         KumoMTA would refuse every group that contains this VMTA.",
        shown(vmta),
        shown(address)
    )
}

/// Bounded and without control characters: the text is shown and logged.
fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_address_is_accepted() {
        for address in ["203.0.113.5", "2001:db8::5", "::1"] {
            assert!(check(address).is_ok(), "{address}");
        }
    }

    #[test]
    fn a_mask_a_port_a_name_and_blanks_are_refused() {
        for address in [
            "203.0.113.5/25",
            "203.0.113.5:25",
            "2001:db8::/64",
            "[2001:db8::5]",
            "mx.example.com",
            " 203.0.113.5",
            "203.0.113.5 ",
            "203.0.113",
            "",
        ] {
            let err = check(address).unwrap_err().to_string();
            assert!(err.contains("not a single IP address"), "{address}: {err}");
        }
    }

    #[test]
    fn what_is_shown_is_short_and_printable() {
        let text = problem("mx\n02", &"9".repeat(500));
        assert!(!text.contains('\n'));
        assert!(text.len() < 300, "{}", text.len());
    }
}
