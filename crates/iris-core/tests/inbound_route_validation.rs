//! Spec 004 US4 (T030): boundary validation of inbound-route delivery fields
//! (data-model **InboundRouteDelivery**). The action's required destination shape
//! is enforced — absolute `maildir_path`, parseable http(s) `webhook_url` — plus
//! the scan/match enums.

use iris_core::repo::NewInboundRoute;

fn base() -> NewInboundRoute {
    NewInboundRoute {
        domain: "mail.example.com".into(),
        kind: "maildir".into(),
        destination: "/var/mail/domain_part/local_part".into(),
        spam_scan: "off".into(),
        match_kind: "domain".into(),
        webhook_sign: false,
        webhook_secret_enc: String::new(),
        enabled: true,
    }
}

#[test]
fn maildir_requires_absolute_path() {
    let mut r = base();
    assert!(r.validate().is_ok(), "absolute path accepted");
    r.destination = "var/mail/relative".into();
    assert!(r.validate().is_err(), "relative maildir path rejected");
}

#[test]
fn webhook_requires_http_url() {
    let mut r = base();
    r.kind = "webhook".into();
    r.destination = "https://app.example/inbound".into();
    assert!(r.validate().is_ok(), "https webhook url accepted");
    r.destination = "app.example/inbound".into();
    assert!(
        r.validate().is_err(),
        "non-url webhook destination rejected"
    );
    r.destination = "ftp://app.example".into();
    assert!(r.validate().is_err(), "non-http scheme rejected");
}

#[test]
fn unknown_kind_scan_and_match_rejected() {
    let mut r = base();
    r.kind = "smtp".into();
    assert!(r.validate().is_err(), "unknown action rejected");

    let mut r = base();
    r.spam_scan = "maybe".into();
    assert!(r.validate().is_err(), "unknown spam_scan rejected");

    let mut r = base();
    r.match_kind = "regex".into();
    assert!(r.validate().is_err(), "unknown match_kind rejected");
}

#[test]
fn empty_match_kind_defaults_valid() {
    let mut r = base();
    r.match_kind = String::new();
    assert!(
        r.validate().is_ok(),
        "empty match_kind is valid (defaults to domain)"
    );
}

#[test]
fn signed_webhook_requires_an_encrypted_secret() {
    // The plaintext is encrypted out of band, but a SIGNED webhook route must carry
    // the resulting (encrypted) token so the materializer has something to write.
    let mut r = base();
    r.kind = "webhook".into();
    r.destination = "https://app.example/inbound".into();
    r.webhook_sign = true;
    assert!(
        r.validate().is_err(),
        "signed webhook with no secret rejected"
    );
    r.webhook_secret_enc = "AES-GCM-token".into();
    assert!(
        r.validate().is_ok(),
        "signed webhook with a secret accepted"
    );
}

#[test]
fn unsigned_webhook_needs_no_secret_and_non_webhook_rejects_one() {
    let mut r = base();
    r.kind = "webhook".into();
    r.destination = "https://app.example/inbound".into();
    assert!(r.validate().is_ok(), "unsigned webhook needs no secret");

    // A maildir/forward route must not carry a webhook signing secret.
    let mut r = base();
    r.webhook_secret_enc = "AES-GCM-token".into();
    assert!(
        r.validate().is_err(),
        "non-webhook route with a secret rejected"
    );
}
