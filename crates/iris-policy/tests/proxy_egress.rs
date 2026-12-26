//! kumo-proxy (cross-node) egress rendering: a VMTA with `proxy_server` set must
//! render a SOCKS5-proxied egress source (binding its IP on the proxy host),
//! while a plain VMTA binds its IP locally. Both kinds must still lint clean.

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
        owner_node: None,
        enabled: true,
    }
}

fn render_with(vmtas: Vec<Vmta>) -> String {
    let snap = ConfigSnapshot {
        vmtas,
        ..Default::default()
    };
    let rendered = render(&snap).unwrap();
    assert!(
        rendered.is_valid(),
        "rendered policy must be valid Lua; issues: {:?}",
        rendered.lint_issues
    );
    rendered.content
}

#[test]
fn proxied_vmta_renders_socks5_egress_source() {
    let content = render_with(vec![vmta(
        "v-proxied",
        "198.51.100.7",
        Some("10.0.0.2:5000"),
    )]);
    // The proxy and the IP to bind on the proxy host are both emitted on the source.
    assert!(
        content.contains("socks5_proxy_server = '10.0.0.2:5000'"),
        "expected SOCKS5 proxy server in:\n{content}"
    );
    assert!(
        content.contains("socks5_proxy_source_address = '198.51.100.7'"),
        "expected SOCKS5 proxy source address in:\n{content}"
    );
    // A proxied source must NOT also bind the address locally. The leading space
    // distinguishes the local `source_address` from `socks5_proxy_source_address`.
    assert!(
        !content.contains(" source_address = '198.51.100.7'"),
        "proxied VMTA must not set a local source_address:\n{content}"
    );
}

#[test]
fn plain_vmta_binds_locally_without_proxy() {
    let content = render_with(vec![vmta("v-direct", "198.51.100.8", None)]);
    assert!(
        content.contains("source_address = '198.51.100.8'"),
        "expected a local source_address in:\n{content}"
    );
    assert!(
        !content.contains("socks5_proxy_server"),
        "a VMTA without a proxy must not emit SOCKS5 config:\n{content}"
    );
}

#[test]
fn ehlo_and_tls_stay_on_the_egress_path() {
    // Identity/TLS tuning remains on the path; only the IP binding moved to the source.
    let content = render_with(vec![vmta("v-direct", "198.51.100.8", None)]);
    assert!(
        content.contains("ehlo_domain = 'v-direct.egress.test'"),
        "{content}"
    );
    assert!(
        content.contains("enable_tls = domain_tls or 'Opportunistic'"),
        "{content}"
    );
}
