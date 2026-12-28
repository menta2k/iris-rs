//! T013 tests: defaults, YAML load, env overrides, fail-fast validation.

use iris_config::Config;

#[test]
fn defaults_when_no_file() {
    let cfg = Config::default();
    assert_eq!(cfg.server.http.addr, ":8080");
    assert!(cfg.kumomta.stub);
    assert!(cfg.rspamd.stub);
    assert!(cfg.auth.mfa_required);
    assert!(!cfg.auth.dev_bypass);
}

#[test]
fn validate_requires_session_secret_unless_dev_bypass() {
    let mut cfg = Config::default();
    assert!(
        cfg.validate().is_err(),
        "empty secret without dev_bypass must fail"
    );

    cfg.auth.dev_bypass = true;
    assert!(
        cfg.validate().is_ok(),
        "dev_bypass waives the secret requirement"
    );

    cfg.auth.dev_bypass = false;
    cfg.auth.session_token_secret = "a-secret".into();
    assert!(
        cfg.validate().is_err(),
        "session secret alone is not enough — secret_key is also required"
    );

    cfg.auth.secret_key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".into();
    assert!(cfg.validate().is_ok(), "both secrets set → ok");
}

#[test]
fn env_override_applies() {
    let mut cfg = Config::default();
    // SAFETY-free: set_var is safe in tests here; we restore nothing since each
    // test process is isolated per `cargo test` binary run.
    std::env::set_var("IRIS_HTTP_ADDR", ":9999");
    std::env::set_var("IRIS_AUTH_DEV_BYPASS", "true");
    cfg.apply_env_overrides();
    assert_eq!(cfg.server.http.addr, ":9999");
    assert!(cfg.auth.dev_bypass);
    std::env::remove_var("IRIS_HTTP_ADDR");
    std::env::remove_var("IRIS_AUTH_DEV_BYPASS");
}

#[test]
fn redis_cluster_defaults_off() {
    let cfg = Config::default();
    assert!(!cfg.data.redis.cluster);
    assert_eq!(cfg.data.redis.addr, "localhost:6379");
}

#[test]
fn redis_cluster_env_override_and_seed_addrs() {
    let mut cfg = Config::default();
    std::env::set_var("IRIS_REDIS_CLUSTER", "true");
    std::env::set_var("IRIS_REDIS_ADDR", "node-a:6379,node-b:6379, node-c:6379");
    cfg.apply_env_overrides();
    assert!(cfg.data.redis.cluster);
    let nodes: Vec<&str> = cfg
        .data
        .redis
        .addr
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(nodes, ["node-a:6379", "node-b:6379", "node-c:6379"]);
    std::env::remove_var("IRIS_REDIS_CLUSTER");
    std::env::remove_var("IRIS_REDIS_ADDR");
}

#[test]
fn min_conns_cannot_exceed_max() {
    let mut cfg = Config::default();
    cfg.auth.session_token_secret = "x".into();
    cfg.data.database.min_conns = 99;
    cfg.data.database.max_conns = 10;
    assert!(cfg.validate().is_err());
}

#[test]
fn cluster_defaults_off() {
    let cfg = Config::default();
    assert!(!cfg.cluster.enabled);
    assert_eq!(cfg.cluster.node_id, "iris-1");
    assert!(cfg.cluster.peers.is_empty());
    // Disabled cluster never blocks validation (single-node default path).
    let mut c = Config::default();
    c.auth.dev_bypass = true;
    assert!(c.validate().is_ok());
}

#[test]
fn enabled_cluster_requires_node_peers_and_secret() {
    let mut cfg = Config::default();
    cfg.auth.dev_bypass = true; // waive auth secrets so we isolate cluster rules
    cfg.cluster.enabled = true;
    cfg.cluster.allow_insecure = true; // waive the https rule; covered separately
    cfg.cluster.node_id = "iris-1".into();
    cfg.cluster.bind = "0.0.0.0:7000".into();
    cfg.cluster.peers.clear();
    assert!(
        cfg.validate().is_err(),
        "enabled cluster with no peers must fail"
    );

    cfg.cluster.peers = vec!["iris-2@iris-2:7000".into()];
    // bind is required regardless of dev_bypass.
    cfg.cluster.bind.clear();
    assert!(
        cfg.validate().is_err(),
        "enabled cluster needs a bind address"
    );
    cfg.cluster.bind = "0.0.0.0:7000".into();

    cfg.cluster.secret.clear();
    // dev_bypass waives the secret requirement; without it, secret is required.
    assert!(cfg.validate().is_ok(), "dev_bypass waives cluster.secret");
    cfg.auth.dev_bypass = false;
    cfg.auth.session_token_secret = "s".into();
    cfg.auth.secret_key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff".into();
    assert!(
        cfg.validate().is_err(),
        "enabled cluster without secret must fail"
    );
    // A too-short secret is weak HMAC key material and is also rejected.
    cfg.cluster.secret = "short".into();
    assert!(
        cfg.validate().is_err(),
        "a <32-char cluster.secret must fail"
    );
    cfg.cluster.secret = "cluster-shared-secret-at-least-32-chars".into();
    assert!(
        cfg.validate().is_ok(),
        "node_id + peers + bind + strong secret ⇒ ok"
    );
}

#[test]
fn enabled_cluster_requires_https_peers_unless_allow_insecure() {
    let mut cfg = Config::default();
    cfg.auth.dev_bypass = true;
    cfg.cluster.enabled = true;
    cfg.cluster.node_id = "iris-1".into();
    cfg.cluster.bind = "0.0.0.0:7000".into();

    // Bare host:port (defaults to http on the wire) is rejected by default.
    cfg.cluster.peers = vec!["iris-2@iris-2:7000".into()];
    assert!(
        cfg.validate().is_err(),
        "plaintext peer URL must fail when allow_insecure is off"
    );

    // Explicit http:// is likewise rejected.
    cfg.cluster.peers = vec!["iris-2@http://iris-2:7000".into()];
    assert!(cfg.validate().is_err(), "http:// peer URL must fail");

    // https:// passes.
    cfg.cluster.peers = vec!["iris-2@https://iris-2:7000".into()];
    assert!(cfg.validate().is_ok(), "https:// peer URL is accepted");

    // The opt-out restores the previous (plaintext-tolerant) behavior.
    cfg.cluster.peers = vec!["iris-2@iris-2:7000".into()];
    cfg.cluster.allow_insecure = true;
    assert!(
        cfg.validate().is_ok(),
        "allow_insecure waives the https requirement"
    );
}

#[test]
fn cluster_allow_insecure_env_override_applies() {
    let mut cfg = Config::default();
    std::env::set_var("IRIS_CLUSTER_ALLOW_INSECURE", "true");
    cfg.apply_env_overrides();
    assert!(cfg.cluster.allow_insecure);
    std::env::set_var("IRIS_CLUSTER_ALLOW_INSECURE", "false");
    cfg.apply_env_overrides();
    assert!(!cfg.cluster.allow_insecure);
    std::env::remove_var("IRIS_CLUSTER_ALLOW_INSECURE");
}

#[test]
fn debug_output_redacts_all_secrets() {
    let mut cfg = Config::default();
    cfg.auth.session_token_secret = "super-session-secret".into();
    cfg.auth.secret_key = "deadbeefdeadbeefdeadbeefdeadbeef".into();
    cfg.data.redis.password = "valkey-pw".into();
    cfg.data.database.dsn = "postgres://iris:pg-pw@db:5432/iris".into();
    cfg.cluster.secret = "cluster-shared-secret".into();

    // The top-level Config derives Debug, so it must not leak any secret held by
    // a nested struct.
    let dbg = format!("{cfg:?}");

    for secret in [
        "super-session-secret",
        "deadbeefdeadbeefdeadbeefdeadbeef",
        "valkey-pw",
        "pg-pw",
        "cluster-shared-secret",
    ] {
        assert!(
            !dbg.contains(secret),
            "Debug output leaked a secret ({secret}): {dbg}"
        );
    }
    assert!(
        dbg.contains("<redacted>"),
        "expected redaction marker: {dbg}"
    );
}

#[test]
fn cluster_env_overrides_apply() {
    let mut cfg = Config::default();
    std::env::set_var("IRIS_CLUSTER_ENABLED", "true");
    std::env::set_var("IRIS_CLUSTER_NODE_ID", "iris-3");
    std::env::set_var("IRIS_CLUSTER_PEERS", "iris-1@a:7000, iris-2@b:7000 ,");
    std::env::set_var("IRIS_CLUSTER_SECRET", "sek");
    cfg.apply_env_overrides();
    assert!(cfg.cluster.enabled);
    assert_eq!(cfg.cluster.node_id, "iris-3");
    assert_eq!(cfg.cluster.peers, ["iris-1@a:7000", "iris-2@b:7000"]);
    assert_eq!(cfg.cluster.secret, "sek");
    std::env::remove_var("IRIS_CLUSTER_ENABLED");
    std::env::remove_var("IRIS_CLUSTER_NODE_ID");
    std::env::remove_var("IRIS_CLUSTER_PEERS");
    std::env::remove_var("IRIS_CLUSTER_SECRET");
}

// ---- 004 US1: VERP config validation ----

use iris_config::{VerpConfig, VerpDomainMap};

fn enabled_verp() -> VerpConfig {
    VerpConfig {
        enabled: true,
        default_bounce_domain: "bounce.example.com".into(),
        domain_map: vec![],
        hmac_len: 16,
    }
}

#[test]
fn verp_disabled_always_valid() {
    assert!(VerpConfig::default().validate().is_ok());
    // Even with junk fields, a disabled VERP config validates.
    let v = VerpConfig {
        hmac_len: 0,
        ..VerpConfig::default()
    };
    assert!(v.validate().is_ok());
}

#[test]
fn verp_enabled_requires_bounce_domain() {
    // The HMAC key is no longer config (operator-set env, FR-008); only the bounce
    // domain is required when VERP is enabled.
    let mut v = enabled_verp();
    v.default_bounce_domain = "".into();
    assert!(v.validate().is_err());
}

#[test]
fn verp_hmac_len_must_be_in_range() {
    let mut v = enabled_verp();
    v.hmac_len = 4;
    assert!(v.validate().is_err());
    v.hmac_len = 65;
    assert!(v.validate().is_err());
    v.hmac_len = 16;
    assert!(v.validate().is_ok());
}

#[test]
fn verp_domain_map_entries_must_be_complete() {
    let mut v = enabled_verp();
    v.domain_map = vec![VerpDomainMap {
        from_domain: "cars.bg".into(),
        bounce_domain: "".into(),
    }];
    assert!(v.validate().is_err());
}

#[test]
fn verp_resolve_lowercases_domains() {
    let v = VerpConfig {
        enabled: true,
        default_bounce_domain: "Bounce.Example.COM".into(),
        domain_map: vec![VerpDomainMap {
            from_domain: "Cars.BG".into(),
            bounce_domain: "B.Cars.BG".into(),
        }],
        hmac_len: 16,
    };
    let r = v.to_resolved();
    assert_eq!(r.default_bounce_domain, "bounce.example.com");
    assert_eq!(r.domain_map[0].from_domain, "cars.bg");
    assert_eq!(r.domain_map[0].bounce_domain, "b.cars.bg");
}

/// Installations without these settings once had empty Mail Logs.
#[test]
fn mail_is_logged_unless_it_is_turned_off() {
    let with = |transport: &str, url: &str| {
        let kumomta = iris_config::KumoConfig {
            log_transport: transport.into(),
            log_hook_url: url.into(),
            ..Default::default()
        };
        let redis = matches!(
            kumomta.resolve_log_transport(),
            iris_core::LogTransport::RedisStream { .. }
        );
        (redis, kumomta.log_hook().to_string())
    };
    let url = "http://iris/log";
    assert_eq!(with("http", ""), (true, String::new()));
    assert_eq!(with("http", url), (false, url.into()));
    assert!(with("redis_stream", url).0);
    assert_eq!(with("off", ""), (false, String::new()));
    assert_eq!(with("off", url), (false, String::new()));
}
