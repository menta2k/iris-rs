//! Spec 038: the name of a domain to onboard.

use iris_core::onboarding::{normalise_domain, OnboardingState};

#[test]
fn what_is_typed_becomes_a_plain_domain() {
    for (typed, domain) in [
        ("Example.COM", "example.com"),
        ("  example.com.  ", "example.com"),
        ("https://www.example.com/path?x=1", "www.example.com"),
        ("news@Example.com", "example.com"),
        ("mail.example.co.uk", "mail.example.co.uk"),
    ] {
        assert_eq!(normalise_domain(typed).unwrap(), domain, "{typed}");
    }
}

#[test]
fn what_is_no_domain_is_refused() {
    for typed in [
        "",
        "example",
        "exa mple.com",
        "-bad.example.com",
        "a@b@c.com",
        "192.0.2.1",
        "exam'ple.com",
        "ex\nample.com",
    ] {
        assert!(normalise_domain(typed).is_err(), "{typed:?}");
    }
}

#[test]
fn states_have_stable_names() {
    for state in [
        OnboardingState::InProgress,
        OnboardingState::Active,
        OnboardingState::Abandoned,
    ] {
        assert_eq!(OnboardingState::parse(state.as_str()), Some(state));
    }
    assert_eq!(OnboardingState::parse("done"), None);
}
