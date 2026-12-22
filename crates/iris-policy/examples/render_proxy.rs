//! Render a policy with a direct VMTA and a kumo-proxy (SOCKS5) VMTA, printing
//! the Lua to stdout. Used by the mail-routing e2e to feed `kumod --validate`,
//! proving a real kumod accepts the generated proxy policy.
//!
//! Run: `cargo run -p iris-policy --example render_proxy`

use iris_core::entity::Vmta;
use iris_core::ConfigSnapshot;
use iris_policy::render;
use uuid::Uuid;

fn vmta(name: &str, ip: &str, proxy: Option<&str>) -> Vmta {
    Vmta {
        id: Uuid::new_v4(),
        name: name.into(),
        ip_address: ip.into(),
        ehlo_domain: format!("{name}.egress.test"),
        tls_mode: "Opportunistic".into(),
        egress_identity: None,
        proxy_server: proxy.map(Into::into),
        enabled: true,
    }
}

fn main() {
    let snap = ConfigSnapshot {
        vmtas: vec![
            vmta("v-transactional", "10.70.0.31", None),
            vmta("v-shared", "10.70.0.42", Some("10.70.0.42:5000")),
        ],
        ..Default::default()
    };
    let rendered = render(&snap).expect("render");
    assert!(rendered.is_valid(), "lint: {:?}", rendered.lint_issues);
    print!("{}", rendered.content);
}
