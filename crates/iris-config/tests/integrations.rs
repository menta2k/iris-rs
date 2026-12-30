//! Integration modes (spec 010 D4, FR-005/FR-006).

use iris_config::Config;
use iris_core::{IntegrationMode, IntegrationSetting};
use IntegrationMode::{Disabled, Live, Simulated};

const NOT_SET_UP: Option<&str> = Some("no account configured");

/// The tests that load a configuration share the environment.
static ENVIRONMENT: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn config(yaml: &str) -> Result<Config, String> {
    let path = std::env::temp_dir().join(format!("iris-config-{}.yaml", std::process::id()));
    std::fs::write(&path, format!("auth: {{ dev_bypass: true }}\n{yaml}")).unwrap();
    let loaded = Config::load(path.to_str());
    std::fs::remove_file(path).unwrap();
    loaded.map_err(|e| e.message)
}

#[test]
fn auto_follows_the_mail_server() {
    let auto = IntegrationSetting::default();
    assert_eq!(auto, IntegrationSetting::Auto);
    for (stub, missing, mode) in [
        (true, None, Simulated),
        (true, NOT_SET_UP, Simulated),
        (false, None, Live),
        (false, NOT_SET_UP, Disabled),
    ] {
        assert_eq!(auto.resolve(stub, missing).mode, mode, "{stub} {missing:?}");
    }
    let status = auto.resolve(false, NOT_SET_UP);
    assert_eq!(status.reason.as_deref(), NOT_SET_UP);
}

#[test]
fn explicit_settings_win() {
    for stub in [true, false] {
        for missing in [None, NOT_SET_UP] {
            let mode = |s: IntegrationSetting| s.resolve(stub, missing).mode;
            assert_eq!(mode(IntegrationSetting::Simulated), Simulated);
            assert_eq!(mode(IntegrationSetting::Disabled), Disabled);
            let expected = if missing.is_some() { Disabled } else { Live };
            assert_eq!(mode(IntegrationSetting::Live), expected);
        }
    }
    // Whatever is not live says why.
    for s in [IntegrationSetting::Simulated, IntegrationSetting::Disabled] {
        assert!(s.resolve(false, None).reason.is_some());
    }
    assert!(IntegrationSetting::Live
        .resolve(false, None)
        .reason
        .is_none());
}

#[test]
fn yaml_and_environment() {
    let _guard = ENVIRONMENT.lock().unwrap();
    let cfg =
        config("kumomta: { stub: false }\nintegrations: { mailbox: disabled, certificates: live }")
            .unwrap();
    assert_eq!(cfg.integrations.mailbox, IntegrationSetting::Disabled);
    assert_eq!(cfg.integrations.certificates, IntegrationSetting::Live);
    assert_eq!(cfg.integrations.notifications, IntegrationSetting::Auto);
    let settings = cfg.integration_settings();
    assert!(!settings.mail_server_simulated);
    assert_eq!(settings.mailbox, IntegrationSetting::Disabled);

    assert!(config("integrations: { mailbox: on }").is_err());

    std::env::set_var("IRIS_INTEGRATIONS_NOTIFICATIONS", "Simulated");
    let cfg = config("").unwrap();
    assert_eq!(
        cfg.integrations.notifications,
        IntegrationSetting::Simulated
    );
    std::env::set_var("IRIS_INTEGRATIONS_NOTIFICATIONS", "maybe");
    let problem = config("").unwrap_err();
    assert!(
        problem.contains("IRIS_INTEGRATIONS_NOTIFICATIONS"),
        "{problem}"
    );
    std::env::remove_var("IRIS_INTEGRATIONS_NOTIFICATIONS");
}

#[test]
fn a_wrong_address_is_refused_at_startup() {
    let _guard = ENVIRONMENT.lock().unwrap();
    assert!(config("injection: { smtp_addr: 'mail.example:587' }").is_ok());
    assert!(config("injection: { smtp_addr: 'mail.example' }").is_err());

    let port = |addr: &str| {
        config(&format!(
            "server: {{ http: {{ addr: '127.0.0.1:8080' }} }}\ninjection: {{ http_addr: '{addr}' }}"
        ))
    };
    assert_eq!(port("").unwrap().injection.own_address(), None);
    let own = port(":8025").unwrap();
    assert_eq!(own.injection.own_address(), Some(":8025"));
    for free in ["127.0.0.1:8025", "[::]:8025", "10.0.0.1:8080"] {
        assert!(port(free).is_ok(), "{free}");
    }
    for bad in [
        ":8080",
        "0.0.0.0:8080",
        "127.0.0.1:8080",
        "8025",
        ":0",
        ":x",
        ":99999",
    ] {
        let error = port(bad).unwrap_err().to_string();
        assert!(error.contains("injection.http_addr"), "{bad}: {error}");
    }
    assert!(config("integrations: { acme_dns_servers: ['nonsense'] }").is_err());
}
