//! Text that users enter cannot become code in the generated policy.

mod support;

use iris_core::{
    BounceDomainMapping, ConfigSnapshot, DkimSigner, InboundRouteEntry, TlsPolicyEntry,
};
use iris_policy::render;
use serde_json::json;
use support::{group, listener, rule, vmta};

const EVIL: &str = "x'}) os.execute('PWNED') --\\\n os.execute('PWNED')";

/// The code of a Lua text, without its strings and comments.
fn code(lua: &str) -> String {
    let mut out = String::new();
    let mut chars = lua.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => {
                while let Some(s) = chars.next() {
                    if s == '\\' {
                        chars.next();
                    } else if s == c {
                        break;
                    }
                }
                out.push_str("''");
            }
            '-' if chars.peek() == Some(&'-') => {
                for s in chars.by_ref() {
                    if s == '\n' {
                        break;
                    }
                }
                out.push('\n');
            }
            c => out.push(c),
        }
    }
    out
}

fn poisoned() -> ConfigSnapshot {
    let evil = || EVIL.to_string();
    let mut s = ConfigSnapshot::default();
    s.global.log_hook_url = evil();
    s.global.rspamd_url = evil();
    s.global.suppression_redis_url = evil();
    s.global.cluster_throttles = true;
    s.global.pinned_pools = vec![evil()];
    s.global.path_tuning.connect_timeout = evil();
    s.global.path_tuning.idle_timeout = evil();
    s.global.shaping.enabled = true;
    s.global.shaping.files = vec![evil()];
    s.global.shaping.tsa_url = evil();
    s.global.scan_enrichment.result_stream = evil();
    s.global.verp.enabled = true;
    s.global.verp.default_bounce_domain = evil();
    s.global.verp.accepted_domains = vec![evil()];
    s.global.verp.domain_map = vec![BounceDomainMapping {
        from_domain: evil(),
        bounce_domain: evil(),
    }];
    let mut l = listener("l", None);
    l.kind = "submission".into();
    (l.bind, l.hostname) = (evil(), evil());
    (l.relay_allowlist, l.allowed_from_domains) = (vec![evil()], vec![evil()]);
    (l.tls_enabled, l.tls_cert_path, l.tls_key_path) = (true, evil(), evil());
    s.listeners = vec![l];
    let mut v = vmta(EVIL, EVIL);
    (v.ehlo_domain, v.proxy_server) = (evil(), Some(evil()));
    s.vmta_groups = vec![group(EVIL, &[&v])];
    s.vmtas = vec![v];
    for kind in [
        "mailclass",
        "recipient_email",
        "recipient_domain",
        "sender_ip",
    ] {
        let mut r = rule(1, EVIL);
        r.match_type = kind.into();
        (r.match_header, r.match_recipient, r.match_sender_ip) =
            (Some(evil()), Some(evil()), Some(evil()));
        r.match_conditions = json!({ "equals": EVIL });
        s.routing_rules.push(r.clone());
        r.match_conditions = json!({ "any": [{ "header": EVIL, "value": EVIL }] });
        s.routing_rules.push(r);
    }
    s.dkim_signers = vec![DkimSigner {
        domain: evil(),
        selector: evil(),
        key_path: evil(),
    }];
    s.tls_policies = vec![TlsPolicyEntry {
        domain: evil(),
        mode: evil(),
    }];
    for kind in ["maildir", "webhook", EVIL] {
        s.inbound_routes.push(InboundRouteEntry {
            domain: evil(),
            kind: kind.into(),
            destination: evil(),
            ..Default::default()
        });
    }
    s.smtp_auth_users = vec![evil()];
    s
}

#[test]
fn entered_text_stays_text() {
    let policy = render(&poisoned()).unwrap();
    // The address of the poisoned VMTA is reported, and is no reason to stop looking.
    let lua = iris_policy::lint(&policy.content);
    assert!(lua.is_empty(), "{lua:?}");
    assert!(policy.lint_issues.iter().all(|i| i.starts_with("VMTA ")));
    assert!(policy.content.matches("PWNED").count() > 60);
    let code = code(&policy.content);
    let line = code.lines().find(|l| l.contains("PWNED"));
    assert_eq!(line, None);
}
