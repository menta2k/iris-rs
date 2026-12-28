//! Spec 028: sending limits counted over all nodes, as a setting of the whole cluster.

mod support;

use std::sync::Arc;

use iris_core::ConfigCatalog;
use iris_policy::PolicyService;
use support::{FakeAudit, FakeCatalog, FakeState, RecordingMta};

const REDIS: &str = "redis://127.0.0.1/0";

fn service(setting: bool, file: bool, cluster: bool, redis: &str) -> PolicyService {
    let catalog = ConfigCatalog {
        cluster_throttles: setting,
        ..Default::default()
    };
    PolicyService::new(
        Arc::new(FakeCatalog::with(catalog)),
        Arc::new(FakeState::default()),
        Arc::new(FakeAudit::default()),
        Arc::new(RecordingMta::default()),
    )
    .with_suppression_redis(redis, false)
    .with_cluster(cluster)
    .with_egress_tuning(file, vec![], Default::default(), Default::default())
}

#[tokio::test]
async fn limits_are_shared_if_the_setting_or_the_file_says_so() {
    for (setting, file, cluster, redis, shared) in [
        (false, false, true, REDIS, false),
        (true, false, true, REDIS, true),
        (false, true, true, REDIS, true),
        // Nothing to share with, or nothing to count in.
        (true, true, false, REDIS, false),
        (true, true, true, "", false),
    ] {
        let case = format!("{setting} {file} {cluster} {redis:?}");
        let service = service(setting, file, cluster, redis);
        let pending = service.pending().await.unwrap();
        assert!(
            pending.policy.is_valid(),
            "{:?}",
            pending.policy.lint_issues
        );
        let rendered = &pending.policy.content;
        assert_eq!(
            rendered.contains("configure_redis_throttles"),
            shared,
            "{case}"
        );
        // The warm-up divides the numbers of a day by this.
        assert_eq!(pending.snapshot.global.cluster_throttles, shared, "{case}");
        assert_eq!(service.limits_shared().await.unwrap(), shared, "{case}");
    }
}

/// Connections counted in Redis would keep all mail waiting while Redis is down.
#[tokio::test]
async fn connections_are_shared_only_if_a_limit_is_configured() {
    for (max, shared, unwanted) in [
        (0, "connection_limit = 'local:32'", "connection_limit = 0"),
        (5, "connection_limit = 5", "local:"),
    ] {
        let tuning = iris_core::EgressPathTuning {
            max_connections_per_source: max,
            ..Default::default()
        };
        let service = service(true, false, true, REDIS).with_egress_tuning(
            false,
            vec![],
            tuning,
            Default::default(),
        );
        let policy = service.pending().await.unwrap().policy;
        assert!(policy.is_valid(), "{:?}", policy.lint_issues);
        assert!(policy.content.contains(shared), "{}", policy.content);
        assert!(!policy.content.contains(unwanted), "{}", policy.content);
    }
    let off = service(false, false, true, REDIS).pending().await.unwrap();
    assert!(!off.policy.content.contains("connection_limit"));
}

#[tokio::test]
async fn kumomta_restarts_to_follow_it() {
    let init = |on| async move {
        let pending = service(on, false, true, REDIS).pending().await.unwrap();
        pending.policy.init_checksum
    };
    assert_ne!(init(false).await, init(true).await);
}
