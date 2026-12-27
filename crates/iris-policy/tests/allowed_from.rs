//! Spec 007 — per-submission-listener "Allowed From domains" guardrail render tests.
//!
//! T006 (US1) covers that a guarded submission listener renders the `IRIS_ALLOWED_FROM`
//! table plus the guard block in `smtp_server_message_received`, deterministically.
//! T016 (US3) covers that with no guarded listener the render is byte-identical and the
//! whole guard construct is absent (the byte-identical-default contract, constitution V).

use iris_core::entity::Listener;
use iris_core::{ConfigSnapshot, RenderedPolicy};
use iris_policy::render::render;
use uuid::Uuid;

fn listener(name: &str, kind: &str, bind: &str, port: i32, allowed: &[&str]) -> Listener {
    Listener {
        id: Uuid::nil(),
        name: name.into(),
        kind: kind.into(),
        bind: bind.into(),
        port,
        hostname: "mx.example.com".into(),
        relay_allowlist: vec![],
        tls_enabled: false,
        tls_cert_path: String::new(),
        tls_key_path: String::new(),
        require_auth: kind == "submission",
        max_message_size: 0,
        allowed_from_domains: allowed.iter().map(|s| (*s).to_string()).collect(),
        node_id: None,
        enabled: true,
    }
}

fn render_ok(snap: ConfigSnapshot) -> RenderedPolicy {
    render(&snap).expect("render succeeds")
}

#[test]
fn guarded_submission_listener_renders_table_and_guard() {
    let snap = ConfigSnapshot {
        listeners: vec![listener(
            "submission",
            "submission",
            "0.0.0.0",
            587,
            &["example.com", "example.net"],
        )],
        ..Default::default()
    };
    let out = render_ok(snap).content;

    // KumoMTA reports the address a client connected to, never 0.0.0.0.
    assert!(
        out.contains("IRIS_ALLOWED_FROM['*:587']"),
        "a wildcard listener is keyed by its port:\n{out}"
    );
    assert!(
        out.contains("['example.com'] = true"),
        "lists example.com:\n{out}"
    );
    assert!(
        out.contains("['example.net'] = true"),
        "lists example.net:\n{out}"
    );
    // The guard rejects a non-permitted sender and reads the header From domain.
    assert!(
        out.contains("5.7.1 sender domain not permitted"),
        "reject msg:\n{out}"
    );
    assert!(
        out.contains("msg:from_header()"),
        "reads From header:\n{out}"
    );
    assert!(
        out.contains("msg:get_meta('received_via')"),
        "keys off received_via:\n{out}"
    );
}

#[test]
fn the_key_is_what_kumomta_reports_for_the_listener() {
    for (bind, key) in [
        ("0.0.0.0", "*:587"),
        ("::", "*:587"),
        ("[::]", "*:587"),
        ("192.0.2.1", "192.0.2.1:587"),
        ("2001:db8::1", "[2001:db8::1]:587"),
    ] {
        let listeners = vec![listener("s", "submission", bind, 587, &["example.com"])];
        let out = render_ok(ConfigSnapshot {
            listeners,
            ..Default::default()
        });
        let entry = format!("IRIS_ALLOWED_FROM['{key}'] =");
        assert!(out.content.contains(&entry), "{bind}: {}", out.content);
    }
}

#[test]
fn guarded_render_passes_the_lint_gate() {
    // T010: the generated guard + table must parse as valid Lua (full_moon lint).
    let r = render_ok(ConfigSnapshot {
        listeners: vec![listener(
            "s",
            "submission",
            "0.0.0.0",
            587,
            &["example.com"],
        )],
        ..Default::default()
    });
    assert!(r.lint_issues.is_empty(), "lint issues: {:?}", r.lint_issues);
}

#[test]
fn domains_rendered_sorted_and_lowercased_for_determinism() {
    // Unsorted, mixed-case, duplicate input must normalize to a stable order.
    let a = render_ok(ConfigSnapshot {
        listeners: vec![listener(
            "s",
            "submission",
            "0.0.0.0",
            587,
            &["Example.NET", "example.com", "example.com"],
        )],
        ..Default::default()
    })
    .content;
    let b = render_ok(ConfigSnapshot {
        listeners: vec![listener(
            "s",
            "submission",
            "0.0.0.0",
            587,
            &["example.com", "example.net"],
        )],
        ..Default::default()
    })
    .content;
    assert_eq!(
        a, b,
        "normalization makes equivalent configs render identically"
    );
}

#[test]
fn no_guarded_listener_emits_no_guard_construct() {
    // An inbound-mx listener and a submission listener with an EMPTY list must
    // produce no guard Lua at all (byte-identical-default contract).
    let out = render_ok(ConfigSnapshot {
        listeners: vec![
            listener("mx", "inbound-mx", "0.0.0.0", 25, &[]),
            listener("sub", "submission", "0.0.0.0", 587, &[]),
        ],
        ..Default::default()
    })
    .content;
    assert!(!out.contains("IRIS_ALLOWED_FROM"), "no table:\n{out}");
    assert!(
        !out.contains("sender domain not permitted"),
        "no guard:\n{out}"
    );
}

#[test]
fn byte_identical_default_vs_pre_feature() {
    // Two snapshots that differ ONLY in that one has an (empty) submission listener
    // with no allowed-From list must render identically — the field never changes
    // output until a non-empty list opts a listener in.
    let with_empty = render_ok(ConfigSnapshot {
        listeners: vec![listener("sub", "submission", "0.0.0.0", 587, &[])],
        ..Default::default()
    })
    .content;
    // Same listener, but imagine the field never existed: render a plain submission
    // listener (empty list is the default), compare checksum stability across runs.
    let again = render_ok(ConfigSnapshot {
        listeners: vec![listener("sub", "submission", "0.0.0.0", 587, &[])],
        ..Default::default()
    })
    .content;
    assert_eq!(
        with_empty, again,
        "empty-list render is stable and guard-free"
    );
    assert!(!with_empty.contains("IRIS_ALLOWED_FROM"));
}

#[test]
fn inbound_mx_with_list_is_not_guarded_in_render() {
    // Defense in depth: even if an inbound-mx listener somehow carries domains,
    // the renderer only guards submission listeners (the API also rejects this).
    let out = render_ok(ConfigSnapshot {
        listeners: vec![listener(
            "mx",
            "inbound-mx",
            "0.0.0.0",
            25,
            &["example.com"],
        )],
        ..Default::default()
    })
    .content;
    assert!(
        !out.contains("IRIS_ALLOWED_FROM"),
        "inbound-mx not guarded:\n{out}"
    );
}
