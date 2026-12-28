//! Spec 004 US3 (SC-009): selecting the `RedisStream` log transport emits a log
//! hook that XADDs records to the stream the `log-stream` worker consumes, with the
//! `record` field it reads; `Http` (the default) renders the existing HTTP hook
//! unchanged, and the bare default stays byte-identical (golden covers that).

use iris_core::snapshot::{LogTransport, ResolvedGlobalSettings};
use iris_core::ConfigSnapshot;
use iris_policy::render;

#[test]
fn redis_stream_transport_emits_xadd_hook() {
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            // The HTTP hook URL is also set, to prove redis mode takes precedence.
            log_hook_url: "http://iris:8080/log".into(),
            suppression_redis_url: "redis://127.0.0.1:6379/0".into(),
            log_transport: LogTransport::RedisStream {
                stream: "iris.mail.events".into(),
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid(), "lint issues: {:?}", r.lint_issues);
    assert!(
        r.content
            .contains("'XADD', 'iris.mail.events', '*', 'record', message:get_data()"),
        "expected redis-direct XADD with the record field:\n{}",
        r.content
    );
    // Redis mode replaces the HTTP POST entirely (no per-record HTTP).
    assert!(
        !r.content.contains("client:post('http://iris:8080/log')"),
        "HTTP hook must not render in redis mode:\n{}",
        r.content
    );
}

#[test]
fn http_transport_unchanged() {
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            log_hook_url: "http://iris:8080/log".into(),
            // Default LogTransport::Http.
            ..Default::default()
        },
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid());
    assert!(
        r.content.contains("client:post('http://iris:8080/log')"),
        "HTTP hook should render in default (http) mode:\n{}",
        r.content
    );
    assert!(
        !r.content.contains("'XADD'"),
        "no redis hook in http mode:\n{}",
        r.content
    );
}

#[test]
fn redis_stream_without_seed_falls_back() {
    // RedisStream selected but no redis seed → cannot open a connection, so the
    // redis branch is skipped; the HTTP hook (if configured) still serves.
    let snap = ConfigSnapshot {
        global: ResolvedGlobalSettings {
            log_hook_url: "http://iris:8080/log".into(),
            log_transport: LogTransport::RedisStream {
                stream: "iris.mail.events".into(),
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let r = render(&snap).unwrap();
    assert!(r.is_valid());
    assert!(!r.content.contains("'XADD'"));
    assert!(r.content.contains("client:post('http://iris:8080/log')"));
}

/// Spec 012: only with the setting on, receptions and failed attempts are shipped.
#[test]
fn message_events_are_shipped_only_when_recorded() {
    for redis in [false, true] {
        let global = |record_message_events| ResolvedGlobalSettings {
            log_hook_url: "http://iris:8080/log".into(),
            suppression_redis_url: "redis://127.0.0.1:6379/0".into(),
            log_transport: if redis {
                LogTransport::RedisStream {
                    stream: "iris.mail.events".into(),
                }
            } else {
                LogTransport::Http
            },
            record_message_events,
            ..Default::default()
        };
        let policy = |on| {
            let snapshot = ConfigSnapshot {
                global: global(on),
                ..Default::default()
            };
            render(&snapshot).unwrap()
        };
        let (off, on) = (policy(false), policy(true));
        assert!(on.is_valid(), "{:?}", on.lint_issues);
        assert!(off.content.contains("'TransientFailure' then"));
        assert!(!on.content.contains("'TransientFailure' then"));
        assert_eq!(off.init_checksum, on.init_checksum, "a reload is enough");
    }
    let json = serde_json::to_string(&ResolvedGlobalSettings::default()).unwrap();
    assert!(!json.contains("record_message_events"), "changes revisions");
}

/// KumoMTA sets up log hooks at start only, so a reload is not enough.
#[test]
fn turning_logging_on_restarts_kumomta() {
    let mut snap = ConfigSnapshot::default();
    snap.global.suppression_redis_url = "redis://r:6379/0".into();
    let off = render(&snap).unwrap();
    snap.global.log_transport = LogTransport::RedisStream {
        stream: "iris.mail.events".into(),
    };
    let on = render(&snap).unwrap();
    assert!(on.is_valid(), "{:?}", on.lint_issues);
    assert_ne!(on.init_checksum, off.init_checksum);
}
