//! Render a policy with a direct VMTA and a kumo-proxy (SOCKS5) VMTA, printing
//! the Lua to stdout. Used by the mail-routing e2e to feed `kumod --validate`,
//! proving a real kumod accepts the generated proxy policy.
//!
//! Run: `cargo run -p iris-policy --example render_proxy`

use iris_core::entity::{RoutingRule, Vmta};
use iris_core::{ConfigSnapshot, ResolvedGlobalSettings};
use iris_policy::render;
use serde_json::json;
use uuid::Uuid;

fn header_rule(priority: i32, value: &str, pool: &str) -> RoutingRule {
    RoutingRule {
        name: String::new(),
        id: Uuid::new_v4(),
        priority,
        match_type: "mailclass".into(),
        match_header: Some("X-Mail-Class".into()),
        match_conditions: json!({ "equals": value }),
        match_recipient: None,
        match_sender_ip: None,
        match_sender_domain: None,
        mailclass: value.into(),
        egress_pool: pool.into(),
        enabled: true,
    }
}

fn vmta(name: &str, ip: &str, proxy: Option<&str>) -> Vmta {
    Vmta {
        id: Uuid::new_v4(),
        name: name.into(),
        ip_address: ip.into(),
        ehlo_domain: format!("{name}.egress.test"),
        tls_mode: "Opportunistic".into(),
        egress_identity: None,
        proxy_server: proxy.map(Into::into),
        owner_node: None,
        enabled: true,
    }
}

fn main() {
    let snap = ConfigSnapshot {
        vmtas: vec![
            vmta("v-transactional", "10.70.0.31", None),
            vmta("v-shared", "10.70.0.42", Some("10.70.0.42:5000")),
        ],
        routing_rules: vec![
            header_rule(10, "transactional", "transactional"),
            header_rule(30, "shared", "shared"),
        ],
        global: ResolvedGlobalSettings {
            log_hook_url: "http://logbridge:4242/log".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let rendered = render(&snap).expect("render");
    print!("{}", rendered.content);
    if !rendered.is_valid() {
        eprintln!("LINT ISSUES: {:?}", rendered.lint_issues);
        std::process::exit(1);
    }
}
