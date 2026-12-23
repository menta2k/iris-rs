//! Spec 004 US4: inbound routes actually deliver — maildir writes to a templated
//! path with secure modes; webhook POSTs raw RFC822 with an HMAC signature header
//! and retries on non-2xx. Routes without a delivery kind are unaffected, and the
//! default render is byte-identical (golden covers that).

use iris_core::snapshot::InboundRouteEntry;
use iris_core::ConfigSnapshot;
use iris_policy::render;

fn route(domain: &str, kind: &str, dest: &str, sign: bool) -> InboundRouteEntry {
    InboundRouteEntry {
        domain: domain.into(),
        kind: kind.into(),
        destination: dest.into(),
        spam_scan: "off".into(),
        webhook_sign: sign,
        match_kind: "domain".into(),
    }
}

#[test]
fn maildir_route_renders_native_maildir_protocol() {
    let snap = ConfigSnapshot {
        inbound_routes: vec![route(
            "mail.example.com",
            "maildir",
            "/var/mail/example/domain_part/local_part",
            false,
        )],
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content
            .contains("maildir_path = '/var/mail/example/domain_part/local_part'"),
        "maildir path:\n{}",
        r.content
    );
    // Secure modes via tonumber (Lua has no octal literals).
    assert!(
        r.content.contains("dir_mode = tonumber('700', 8)"),
        "dir mode:\n{}",
        r.content
    );
    assert!(
        r.content.contains("file_mode = tonumber('600', 8)"),
        "file mode:\n{}",
        r.content
    );
    // The reception hook routes matching mail to this route's queue.
    assert!(
        r.content.contains("msg:set_meta('queue', 'iris_route_0')"),
        "queue routing:\n{}",
        r.content
    );
    assert!(
        r.content.contains("if domain == 'iris_route_0' then"),
        "queue branch:\n{}",
        r.content
    );
}

#[test]
fn webhook_route_posts_rfc822_with_hmac_signature() {
    let snap = ConfigSnapshot {
        inbound_routes: vec![route(
            "hook.example.com",
            "webhook",
            "https://app.example/inbound",
            true,
        )],
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content.contains("kumo.on('make.iris_webhook_0'"),
        "constructor:\n{}",
        r.content
    );
    assert!(
        r.content.contains(
            "client:post('https://app.example/inbound'):header('Content-Type', 'message/rfc822')"
        ),
        "rfc822 POST:\n{}",
        r.content
    );
    // The secret is read from kumod's env at runtime, never inlined into the policy.
    assert!(
        r.content.contains("os.getenv('IRIS_WEBHOOK_SECRET_0')"),
        "runtime secret ref:\n{}",
        r.content
    );
    assert!(
        r.content.contains("kumo.digest.hmac_sha256"),
        "hmac:\n{}",
        r.content
    );
    assert!(
        r.content.contains("'X-Iris-Signature'"),
        "sig header:\n{}",
        r.content
    );
    // Non-2xx raises so kumod retries.
    assert!(
        r.content.contains("error('iris webhook: '"),
        "retry-on-failure:\n{}",
        r.content
    );
    assert!(
        r.content.contains("constructor = 'make.iris_webhook_0'"),
        "queue→constructor:\n{}",
        r.content
    );
}

#[test]
fn webhook_without_signing_omits_signature() {
    let snap = ConfigSnapshot {
        inbound_routes: vec![route(
            "hook.example.com",
            "webhook",
            "https://app.example/inbound",
            false,
        )],
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid());
    assert!(r.content.contains("kumo.on('make.iris_webhook_0'"));
    assert!(
        !r.content.contains("X-Iris-Signature"),
        "no sig without signing:\n{}",
        r.content
    );
    assert!(
        !r.content.contains("IRIS_WEBHOOK_SECRET"),
        "no secret ref without signing:\n{}",
        r.content
    );
}

#[test]
fn address_match_takes_precedence_over_domain_match() {
    // A domain route and an exact-address route for a recipient in that domain:
    // the address route is evaluated first and the domain route is guarded, so an
    // exact recipient wins (FR-033).
    let addr = InboundRouteEntry {
        domain: "vip@mail.example.com".into(),
        kind: "webhook".into(),
        destination: "https://app.example/vip".into(),
        spam_scan: "off".into(),
        webhook_sign: false,
        match_kind: "address".into(),
    };
    let dom = route(
        "mail.example.com",
        "maildir",
        "/var/mail/domain_part",
        false,
    );
    let snap = ConfigSnapshot {
        inbound_routes: vec![dom, addr],
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    // Address route sorts first (iris_route_0) and matches the full user@domain.
    let addr_pos = r
        .content
        .find("(msg:recipient().user .. '@' .. msg:recipient().domain) == 'vip@mail.example.com'")
        .expect("address match rendered");
    let dom_pos = r
        .content
        .find("msg:recipient().domain == 'mail.example.com'")
        .expect("domain match rendered");
    assert!(
        addr_pos < dom_pos,
        "address route must be evaluated before domain route:\n{}",
        r.content
    );
    // Every match after the first is guarded so the earlier (address) one wins.
    assert!(
        r.content
            .matches("msg:get_meta('iris_route_kind') == nil and")
            .count()
            >= 2,
        "both routes guarded by first-match:\n{}",
        r.content
    );
}

#[test]
fn no_delivery_blocks_without_inbound_routes() {
    let r = render(&ConfigSnapshot::default()).unwrap();
    assert!(!r.content.contains("make.iris_webhook"));
    assert!(!r.content.contains("maildir_path"));
    assert!(!r.content.contains("iris_route_0"));
}
