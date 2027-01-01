//! iris — the control-plane binary (T031). Loads config, applies migrations,
//! builds the API router and the worker supervisor, and serves HTTP.
//!
//! Domain handlers and the 13 concrete workers are registered per user story;
//! this wires the foundation so the process boots in stub mode.

use std::sync::Arc;
use std::time::Duration;

use iris_api::{AppState, Services};
use iris_auth::AuthService;
use iris_cluster::{Leadership, PermanentLeader, RaftNode};
use iris_config::Config;
use iris_db::{
    PgAuditRepository, PgBounceRuleRepository, PgCertificateRepository, PgClassificationRepository,
    PgConfigCatalogRepository, PgConfigStateRepository, PgDashboardRepository, PgDkimRepository,
    PgDmarcRepository, PgDsnRepository, PgEventProcessorRepository, PgFeedbackRepository,
    PgGlobalSettingsRepository, PgInboundRepository, PgIngestRepository, PgInjectionRepository,
    PgMailRepository, PgMonitorRepository, PgMonitoringRepository, PgNodeRegistryRepository,
    PgNotificationRepository, PgOutboundRepository, PgRetentionRepository, PgRoleRepository,
    PgRspamdRepository, PgSuppressionRepository, PgTlsPolicyRepository, PgUserRepository,
    PgWorkerErrorRepository, PgWorkerStatusRepository,
};
use iris_policy::PolicyService;
use iris_redis::SuppressionCache;
use iris_secrets::Cipher;
use iris_workers::{
    ConfigReconciler, DbErrorSink, LeaderOnly, RetentionJob, SettingsProvider, StatusPublisher,
    Supervisor,
};
use tracing_subscriber::EnvFilter;

mod database;
mod doctor;
mod host;
mod integrations;
mod kumomta;
mod listen;
mod mta;
mod proxy;
mod redis;
mod service_config;
mod workers;

/// A fixed, well-known AES key used ONLY when `auth.dev_bypass` is set and no
/// real key is configured — never in production (config validation requires a
/// real key otherwise).
const DEV_SECRET_KEY_HEX: &str = "00000000000000000000000000000000000000000000000000000000000000de";

/// How often the cluster config-reconcile worker polls `config_state` for a new
/// published epoch (the correctness backstop; a Valkey kick triggers sooner).
const CONFIG_RECONCILE_INTERVAL_SECS: u64 = 5;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Two TLS implementations are compiled in, so libraries cannot pick one themselves.
    let _ = rustls::crypto::ring::default_provider().install_default();

    if let Some(code) = proxy::command().await {
        std::process::exit(code);
    }
    if let Some(code) = database::command().await {
        std::process::exit(code);
    }
    if let Some(code) = kumomta::command().await {
        std::process::exit(code);
    }
    let config_path = parse_config_arg();
    let cfg = Config::load(config_path.as_deref())?;

    // `iris doctor [--json]` — one-shot health diagnostics over the control
    // plane's dependencies, then exit with a status reflecting the worst check.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "doctor") {
        // Keep probe-level logging out of the human report; the report is the output.
        init_tracing("error");
        let json = args.iter().any(|a| a == "--json");
        let code = doctor::run(&cfg, json).await;
        std::process::exit(code);
    }

    init_tracing(&cfg.log.level);
    tracing::info!(
        "starting iris-rs (stub mode: kumomta={}, rspamd={})",
        cfg.kumomta.stub,
        cfg.rspamd.stub
    );

    // Cluster coordination (spec 002-cluster-ha, T016). Disabled by default ⇒ the
    // permanent-leader shim (single-node, unchanged). Enabled ⇒ the openraft node,
    // which serves authenticated inter-node RPC on `cluster.bind`. The apply-path
    // fencing that consumes this handle is wired later (T033); here we only make
    // the node run and expose a shared `Arc<dyn Leadership>`.
    // `_cluster_node` is held for the process lifetime so the Raft task and its
    // RPC server keep running (it is dropped only at shutdown).
    let (leadership, _cluster_node) = build_leadership(&cfg).await?;
    {
        let st = leadership.state();
        tracing::info!(
            "cluster: enabled={} node={} role={:?} term={}",
            cfg.cluster.enabled,
            st.node_id,
            st.role,
            st.term
        );
    }

    // Storage + migrations (fail fast — constitution Principle VIII).
    let (pool, database) = database::open(&cfg, _cluster_node.as_ref()).await?;
    if cfg.data.database.migrate_on_start {
        iris_db::run_migrations(&pool).await?;
    }

    // Repositories + secret cipher.
    let users = Arc::new(PgUserRepository::new(pool.clone()));
    let roles = Arc::new(PgRoleRepository::new(pool.clone()));
    let audit = Arc::new(iris_api::KeyAudit(Arc::new(PgAuditRepository::new(
        pool.clone(),
    ))));
    let outbound = Arc::new(PgOutboundRepository::new(pool.clone()));
    let config_state = Arc::new(PgConfigStateRepository::new(pool.clone()));
    let mail = Arc::new(PgMailRepository::new(pool.clone()));
    let worker_errors = Arc::new(PgWorkerErrorRepository::new(pool.clone()));
    // Shared by everything that sends ordinary commands. It connects on first
    // use, so the start order of Iris and Redis does not matter (spec 009 D4).
    let redis_handle = redis::handle(&cfg);
    // The SMTP-time suppression lookup; the durable list is in the database.
    let suppression_cache = SuppressionCache::new(redis_handle.clone());
    let dkim = Arc::new(PgDkimRepository::new(pool.clone()));
    let suppressions = Arc::new(PgSuppressionRepository::new(
        pool.clone(),
        Some(suppression_cache.clone()),
    ));
    let ingest: Arc<dyn iris_core::IngestRepository> = Arc::new(PgIngestRepository::new(
        pool.clone(),
        Some(suppression_cache.clone()),
    ));
    let tls = Arc::new(PgTlsPolicyRepository::new(pool.clone()));
    let bounces = Arc::new(PgBounceRuleRepository::new(pool.clone()));
    let causes = Arc::new(iris_db::PgCausePolicyRepository::new(pool.clone()));
    let feedback = Arc::new(PgFeedbackRepository::new(pool.clone()));
    let dmarc = Arc::new(PgDmarcRepository::new(pool.clone()));
    let dmarc_reports: Arc<dyn iris_core::DmarcRepository> = dmarc.clone();
    let complaint_stores: (
        Arc<dyn iris_core::FeedbackRepository>,
        Arc<dyn iris_core::SuppressionRepository>,
    ) = (feedback.clone(), suppressions.clone());
    let inbound = Arc::new(PgInboundRepository::new(pool.clone()));
    // Plain (uncached) injection repo for config assembly + credential materialization
    // (the apply/reconcile read path, not the hot /inject path which uses the cache
    // built below). Only reads usernames + encrypted passwords at apply time.
    let injection_for_policy: Arc<dyn iris_core::repo::InjectionRepository> =
        Arc::new(PgInjectionRepository::new(pool.clone()));
    let rspamd = Arc::new(PgRspamdRepository::new(pool.clone()));
    let monitoring = Arc::new(PgMonitoringRepository::new(pool.clone()));
    let mailbox_fetcher = integrations::mailboxes(&cfg)?;
    let cipher = build_cipher(&cfg)?;

    // Auth service.
    let auth = Arc::new(AuthService::new(
        users.clone(),
        roles.clone(),
        audit.clone(),
        cipher,
        cfg.auth.session_token_secret.clone(),
        cfg.auth.session_ttl,
    ));

    let return_address_secrets =
        Arc::new(iris_db::PgReturnAddressSecretRepository::new(pool.clone()));
    let mta = mta::adapter(&cfg);
    let mta_for_queues = mta.clone();
    let global_settings = Arc::new(PgGlobalSettingsRepository::new(pool.clone()));
    // DNS for the checks: the servers of the global settings, or this node's resolver.
    let check_dns: Arc<dyn iris_selftest::probe::DnsProbe> = Arc::new(iris_workers::CheckDns::new(
        Arc::new(SettingsProvider::new(global_settings.clone())),
    ));
    let mut policy_service = PolicyService::new(
        Arc::new(PgConfigCatalogRepository::new(pool.clone())),
        config_state.clone(),
        audit.clone(),
        mta.clone(),
    )
    .with_log_hook_url(cfg.kumomta.log_hook())
    .with_rspamd_url(if cfg.rspamd.stub {
        String::new()
    } else {
        cfg.rspamd.base_url.clone()
    })
    // kumod reads the suppression list from the same Valkey iris's
    // SuppressionCache writes to (a cluster bootstraps from one seed node).
    .with_suppression_redis(
        if cfg.data.redis.cluster {
            redis::cluster_nodes(&cfg)
                .into_iter()
                .next()
                .unwrap_or_default()
        } else {
            redis::url(&cfg)
        },
        cfg.data.redis.cluster,
    )
    // 004 US1: outbound VERP return-path rewrite + bounce capture. Disabled
    // config renders no VERP policy.
    .with_verp(cfg.verp.to_resolved())
    // 004 US2: mass-mailing throughput tuning. All-default renders nothing.
    .with_cluster(cfg.cluster.enabled)
    .with_egress_tuning(
        cfg.throughput.cluster_throttles,
        cfg.throughput.pinned_pools.clone(),
        cfg.throughput.to_path_tuning(),
        cfg.throughput.to_shaping(),
    )
    // 004 US3: mail-event log transport (http default / redis_stream direct).
    .with_log_transport(cfg.kumomta.resolve_log_transport())
    // 004 US5: rspamd scan enrichment (verdict headers + result stream).
    .with_scan_enrichment(cfg.rspamd.to_scan_enrichment());
    // Standalone mode: materialize the secret files the policy references (DKIM
    // keys, webhook signing secrets) inline on apply, before kumod reloads — the
    // single-node apply path installs locally rather than publishing for the
    // reconcile worker to adopt, so without this a standalone deployment would
    // render a DKIM signer whose 0600 key file was never written and kumod would
    // fail to load the policy. In cluster mode the reconcile worker owns this
    // (below), so the apply path only publishes and these stay unattached.
    if !cfg.cluster.enabled {
        policy_service = policy_service
            .with_materializer(Arc::new(iris_workers::ReturnAddressMaterializer::new(
                return_address_secrets.clone(),
                build_cipher(&cfg)?,
            )))
            .with_materializer(Arc::new(iris_workers::DkimMaterializer::new(
                dkim.clone(),
                build_cipher(&cfg)?,
            )))
            .with_materializer(Arc::new(iris_workers::WebhookSecretMaterializer::new(
                inbound.clone(),
                build_cipher(&cfg)?,
                cfg.kumomta.webhook_secret_env_path.clone(),
            )))
            .with_materializer(Arc::new(
                iris_workers::InjectionCredentialMaterializer::new(
                    injection_for_policy.clone(),
                    build_cipher(&cfg)?,
                    cfg.kumomta.smtp_auth_env_path.clone(),
                ),
            ));
    }
    let policy = Arc::new(policy_service);

    // US1/FR-001: kumod delivers from the applied on-disk policy, independent of
    // iris-rs and Postgres. Surface the policy path at startup so a missing
    // applied policy is visible rather than silently leaving kumod without config.
    if cfg.kumomta.stub {
        tracing::debug!(policy_path = %cfg.kumomta.config_path, "stub MTA: applied-policy path not written to disk");
    } else if std::path::Path::new(&cfg.kumomta.config_path).exists() {
        tracing::info!(policy_path = %cfg.kumomta.config_path, "kumod applied-policy present");
    } else {
        tracing::warn!(policy_path = %cfg.kumomta.config_path, "kumod applied-policy not found — apply config to generate it");
    }

    let classifications = Arc::new(PgClassificationRepository::new(pool.clone()));
    let event_processors = Arc::new(PgEventProcessorRepository::new(pool.clone()));
    let retention = Arc::new(PgRetentionRepository::new(pool.clone()));
    let analytics = Arc::new(iris_db::PgAnalyticsRepository::new(pool.clone()));
    let queues = Arc::new(iris_db::PgQueueRepository::new(pool.clone()));
    let monitor = Arc::new(PgMonitorRepository::new(pool.clone()));
    let dashboard = Arc::new(PgDashboardRepository::new(pool.clone()));
    let submitter = integrations::submitter(&cfg, outbound.clone());
    integrations::log_modes(&cfg);
    let notifier = Arc::new(integrations::notifier(&cfg)?);
    let channels = Arc::new(PgNotificationRepository::new(pool.clone()));
    let alerts = Arc::new(iris_db::PgAlertRepository::new(pool.clone()));
    let blocklists = Arc::new(iris_api::Blocklists::new(
        cfg.integrations.blocklists.clone(),
        Arc::new(iris_api::SystemDns),
    ));
    let ip_health = Arc::new(iris_db::PgIpHealthRepository::new(pool.clone()));
    let ip_checks = Arc::new(iris_workers::IpHealthJob::new(
        ip_health.clone(),
        blocklists.clone(),
        check_dns.clone(),
    ));
    let warmups = Arc::new(iris_db::PgWarmupRepository::new(pool.clone()));
    // Injection auth is wrapped in a Valkey write-through cache so the `/inject`
    // hot path authenticates without a synchronous Postgres read — injection keeps
    // working for known credentials during a Postgres outage (US1 / research D6).
    let injection: Arc<dyn iris_core::repo::InjectionRepository> =
        Arc::new(iris_api::CachingInjectionRepository::new(
            Arc::new(PgInjectionRepository::new(pool.clone())),
            Arc::new(iris_redis::RedisInjectionAuthCache::new(
                redis_handle.clone(),
            )),
        ));

    // Bootstrap the first owner from env on an empty DB (spec FR-009).
    if let (Ok(email), Ok(password)) = (
        std::env::var("IRIS_BOOTSTRAP_ADMIN_EMAIL"),
        std::env::var("IRIS_BOOTSTRAP_ADMIN_PASSWORD"),
    ) {
        auth.ensure_bootstrap_owner(&email, &password).await?;
    }

    // Kept for the cluster reconcile worker, which installs rendered policy via
    // the same MTA adapter the API uses (clone before `mta` moves into Services).
    let mta_for_reconcile = mta.clone();
    // DKIM repo + a cipher for the reconcile worker's secret materializer (clone
    // before `dkim` moves into Services). The cipher is rebuilt from the same
    // configured key; it only ever decrypts to a local 0600 file (003 US3).
    let dkim_for_reconcile = dkim.clone();
    let cipher_for_reconcile = build_cipher(&cfg)?;
    // Inbound repo + cipher for the webhook-secret materializer (004 US4). Clone
    // before `inbound` moves into Services; the cipher only decrypts to a local
    // 0600 env file kumod reads (FR-032). Empty path => materializer is a no-op.
    let inbound_for_reconcile = inbound.clone();
    let webhook_cipher_for_reconcile = build_cipher(&cfg)?;
    let webhook_env_path = cfg.kumomta.webhook_secret_env_path.clone();
    // Injection repo + cipher for the SMTP-AUTH credential materializer (FR-006).
    let injection_for_reconcile = injection_for_policy.clone();
    let smtp_auth_cipher_for_reconcile = build_cipher(&cfg)?;
    let smtp_auth_env_path = cfg.kumomta.smtp_auth_env_path.clone();

    // Node registry (003): per-node identity + adopted config epoch. Shared by the
    // /cluster/status drift view and the reconcile worker. Only surfaced to the API
    // in cluster mode; single-node has no peers to track.
    let node_registry = Arc::new(PgNodeRegistryRepository::new(pool.clone()));
    let deployments = Arc::new(iris_db::PgDeploymentRepository::new(pool.clone()));

    // Config-kick publisher (003 US1): announces a new published epoch so peers
    // reconcile promptly. Cluster-only and best-effort — absent/failed, nodes
    // still converge on the periodic reconcile tick.
    let config_kick = cfg.cluster.enabled.then(|| {
        Arc::new(redis::RedisConfigKicker {
            redis: redis_handle.clone(),
        }) as Arc<dyn iris_api::ConfigKicker>
    });

    // Worker supervisor: failures persist to the worker_error_logs hypertable.
    let supervisor = Supervisor::new(
        Arc::new(DbErrorSink::new(worker_errors.clone())),
        Duration::from_secs(1),
    );

    let worker_status = Arc::new(PgWorkerStatusRepository::new(pool.clone()));
    let status_publisher = StatusPublisher::new(
        worker_status.clone(),
        supervisor.registry(),
        workers::status_node_id(&cfg),
    );

    // API.
    let worker_settings = Arc::new(
        SettingsProvider::new(global_settings.clone())
            .with_rules(bounces.clone())
            .with_causes(causes.clone()),
    );
    let certificates = Arc::new(PgCertificateRepository::new(pool.clone()));
    let probe_services = iris_workers::ProbeServices {
        repo: monitoring.clone(),
        fetcher: mailbox_fetcher.clone(),
        submitter: submitter.clone(),
        dkim: dkim.clone(),
        cipher: build_cipher(&cfg)?,
        injection: cfg
            .injection
            .smtp_auth
            .then(|| injection_for_policy.clone()),
        sender: cfg.integrations.probe_sender.clone(),
        simulated: cfg.integration_settings().mailbox_status().mode
            == iris_core::IntegrationMode::Simulated,
    };
    let dkim_rotations = Arc::new(iris_db::PgDkimRotationRepository::new(pool.clone()));
    let domain_health = Arc::new(iris_db::PgDomainHealthRepository::new(pool.clone()));
    let domain_checker = Arc::new(iris_workers::DomainChecker::new(
        dkim.clone(),
        outbound.clone(),
        domain_health.clone(),
        check_dns.clone(),
    ));
    let warmup_job = iris_workers::WarmupJob {
        schedules: warmups.clone(),
        analytics: analytics.clone(),
        health: ip_health.clone(),
        applied: config_state.clone(),
        nodes: cfg.cluster.enabled.then(|| node_registry.clone() as _),
        limits: Arc::new(iris_redis::RedisWarmupLimits::new(redis_handle.clone())),
    };
    let return_address_keys =
        workers::return_address_keys(&cfg, return_address_secrets.clone(), build_cipher(&cfg)?);
    let return_address_materializer = Arc::new(iris_workers::ReturnAddressMaterializer::new(
        return_address_secrets,
        build_cipher(&cfg)?,
    ));
    let ports = listen::Ports::open(&cfg).await?;
    let services = Services {
        dkim_rotations: dkim_rotations.clone(),
        domain_health,
        domain_checker: domain_checker.clone(),
        messages: Arc::new(iris_db::PgMessageRepository::new(pool.clone())),
        analytics: analytics.clone(),
        warmups: warmups.clone(),
        policy_tests: Arc::new(iris_db::PgPolicyTestRepository::new(pool.clone())),
        ip_health: ip_health.clone(),
        ip_checks: ip_checks.clone(),
        database,
        valkey: workers::spawn_valkey(&cfg, &supervisor, leadership.clone()),
        node_services: Arc::new(iris_db::PgNodeServicesRepository::new(pool.clone())),
        api_keys: Arc::new(iris_db::PgApiKeyRepository::new(pool.clone())),
        proxy_routes: Arc::new(iris_db::PgProxyRouteRepository::new(pool.clone())),
        queues: queues.clone(),
        queue_moves: Arc::new(iris_db::PgQueueMoveRepository::new(pool.clone())),
        return_address_keys: return_address_keys.clone(),
        auth,
        users,
        roles,
        audit: audit.clone(),
        outbound,
        policy,
        mail,
        ingest: ingest.clone(),
        worker_errors,
        worker_status,
        dkim,
        suppression_directory: suppressions.clone(),
        suppressions,
        tls,
        bounces,
        causes,
        onboardings: Arc::new(iris_db::PgOnboardingRepository::new(pool.clone())),
        dsn: Arc::new(PgDsnRepository::new(pool.clone())),
        feedback,
        dmarc,
        inbound,
        rspamd,
        monitoring,
        mailbox_fetcher,
        global_settings,
        classifications,
        event_processors,
        retention: retention.clone(),
        monitor,
        certificates: certificates.clone(),
        notifications: channels.clone(),
        alerts: alerts.clone(),
        dashboard,
        mta,
        notifier: notifier.clone(),
        submitter,
        blocklists,
        integrations: cfg.integration_settings(),
        certificate_dir: cfg.integrations.certificate_dir.clone(),
        cloudflare_api_url: cfg.integrations.cloudflare_api_url.clone(),
        injection,
        idempotence: Arc::new(iris_redis::RedisIdempotenceStore::new(redis_handle.clone())),
        injection_address: ports.injection_address(),
        leadership: leadership.clone(),
        config_epoch: Arc::new(iris_db::PgEpochStore::new(pool.clone())),
        buffer_probe: Arc::new(redis::ClusterBufferProbe {
            redis: redis_handle,
            pool: pool.clone(),
        }),
        cluster_enabled: cfg.cluster.enabled,
        node_registry: if cfg.cluster.enabled {
            Some(node_registry.clone() as Arc<dyn iris_core::NodeRegistryRepository>)
        } else {
            None
        },
        maintenance: deployments.clone(),
        deployments: deployments.clone(),
        traffic: Arc::default(),
        config_kick,
    };
    let state = AppState::with_services(
        cfg.auth.session_token_secret.clone(),
        cfg.auth.dev_bypass,
        services,
    );

    // They connect when they run and keep retrying, so they are always started.
    workers::spawn_log_stream(
        &cfg,
        &supervisor,
        ingest.clone(),
        worker_settings.clone(),
        state.events.clone(),
    );
    workers::spawn_dsn(
        &cfg,
        &supervisor,
        ingest,
        worker_settings.clone(),
        return_address_keys.clone(),
        dmarc_reports,
        iris_workers::FblIngestor::new(complaint_stores.0, complaint_stores.1, worker_settings)
            .with_keys(return_address_keys),
    );
    workers::spawn_suppression_sync(&supervisor, pool.clone(), suppression_cache);
    if cfg.integration_settings().mailbox_status().mode != iris_core::IntegrationMode::Disabled {
        workers::spawn_probes(&supervisor, probe_services, leadership.clone());
    }
    workers::spawn_node_services(&cfg, &supervisor, &pool, mta_for_queues.clone());
    workers::spawn_queues(&cfg, &supervisor, queues, mta_for_queues);
    workers::spawn_proxy_routes(&cfg, &supervisor, &pool);
    supervisor.spawn(Arc::new(LeaderOnly::new(
        Arc::new(iris_workers::StatisticsJob::new(analytics)),
        leadership.clone(),
    )));
    supervisor.spawn(Arc::new(LeaderOnly::new(
        Arc::new(RetentionJob::new(retention.clone())),
        leadership.clone(),
    )));
    workers::spawn_domains(
        &cfg,
        &supervisor,
        domain_checker,
        dkim_rotations,
        config_state.clone(),
        leadership.clone(),
    );
    workers::spawn_sending_ips(&supervisor, ip_checks, warmup_job, leadership.clone());
    let conditions = Arc::new(iris_db::PgAlertConditions::new(pool.clone()));
    let checks = Arc::new(iris_workers::AlertsJob::new(alerts.clone(), conditions));
    supervisor.spawn(Arc::new(LeaderOnly::new(checks, leadership.clone())));
    let sender = Arc::new(iris_workers::AlertSenderJob::new(
        alerts,
        channels,
        notifier,
        build_cipher(&cfg)?,
        cfg.integration_settings().notifications_status(true),
    ));
    supervisor.spawn(Arc::new(LeaderOnly::new(sender, leadership.clone())));
    workers::spawn_certificates(
        &cfg,
        &supervisor,
        certificates,
        || build_cipher(&cfg),
        leadership.clone(),
    )?;
    let publisher = status_publisher.clone();
    let publishing = tokio::spawn(async move { publisher.run().await });

    // Config-propagation reconcile worker (spec 003 US1). Cluster-only: with
    // clustering disabled the leader applies inline and there is nothing to
    // reconcile, so single-node behaviour is unchanged. When enabled, every node
    // (leader included) adopts the published config epoch by rendering its own
    // policy from the shared snapshot + its registered node identity.
    if cfg.cluster.enabled {
        let node_id = leadership.state().node_id.as_str().to_string();
        supervisor.spawn(Arc::new(LeaderOnly::new(
            Arc::new(iris_workers::DeploymentJob::new(deployments.clone(), audit)),
            leadership.clone(),
        )));

        // Self-registration (003 US2, T024, FR-011/012): record this node's
        // self-declared identity so every node can render node-relative egress and
        // the health page can show it. Postgres is the shared source of truth and
        // serializes the per-node upsert (each node owns its own row), so we write
        // directly rather than discovering and POSTing to the leader's HTTP
        // endpoint; the conflict check (globally-unique egress IPs) runs the same
        // either way. Retried with backoff so a momentarily-unreachable PG at boot
        // does not leave the node unregistered.
        {
            let reg = build_node_registration(&cfg, &node_id);
            let registry = node_registry.clone();
            tokio::spawn(async move {
                let mut backoff = Duration::from_secs(1);
                loop {
                    match iris_cluster::validate_and_register(&*registry, &reg).await {
                        Ok(iris_cluster::RegisterOutcome::Registered) => {
                            tracing::info!(node = %reg.node_id, "node identity registered");
                            break;
                        }
                        Ok(iris_cluster::RegisterOutcome::Conflict { ip, owner }) => {
                            tracing::error!(node = %reg.node_id, ip, owner,
                                "node identity CONFLICT: egress IP already owned; flagged conflict in registry");
                            break;
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, backoff_secs = backoff.as_secs(),
                                "node self-registration failed (will retry)");
                            tokio::time::sleep(backoff).await;
                            backoff = (backoff * 2).min(Duration::from_secs(30));
                        }
                    }
                }
            });
        }

        let reconciler = ConfigReconciler::new(
            config_state.clone(),
            node_registry.clone(),
            mta_for_reconcile,
            node_id.clone(),
            i32::try_from(iris_core::CURRENT_POLICY_FORMAT).unwrap_or(i32::MAX),
        )
        .with_deployments(deployments.clone())
        .with_materializer(return_address_materializer)
        .with_materializer(Arc::new(iris_workers::DkimMaterializer::new(
            dkim_for_reconcile,
            cipher_for_reconcile,
        )))
        .with_materializer(Arc::new(iris_workers::WebhookSecretMaterializer::new(
            inbound_for_reconcile,
            webhook_cipher_for_reconcile,
            webhook_env_path,
        )))
        .with_materializer(Arc::new(
            iris_workers::InjectionCredentialMaterializer::new(
                injection_for_reconcile,
                smtp_auth_cipher_for_reconcile,
                smtp_auth_env_path,
            ),
        ));
        let interval = Duration::from_secs(CONFIG_RECONCILE_INTERVAL_SECS);
        // The sender is leaked so the loop never sees a shutdown; the detached
        // task runs until the process exits.
        let (tx, rx) = tokio::sync::watch::channel(false);
        std::mem::forget(tx);

        // Kick-driven prompt convergence: a subscriber task wakes the reconciler
        // on each Valkey kick. Single-node Valkey only (Cluster pub/sub falls back
        // to the periodic tick). The subscriber self-heals by re-subscribing if the
        // connection drops.
        let wake = Arc::new(tokio::sync::Notify::new());
        if !cfg.data.redis.cluster {
            let url = redis::url(&cfg);
            let wake_sub = wake.clone();
            tokio::spawn(async move {
                loop {
                    if let Err(e) = iris_redis::subscribe_config_kick(&url, wake_sub.clone()).await
                    {
                        tracing::warn!(error = %e, "config kick subscriber dropped; retrying in 5s");
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            });
        }

        tokio::spawn(async move {
            tracing::info!(node = %node_id, interval_secs = CONFIG_RECONCILE_INTERVAL_SECS,
                "config reconcile worker started");
            reconciler.run(interval, wake, rx).await;
        });
    }

    tokio::select! {
        served = ports.serve(state) => served?,
        () = shutdown_signal() => {
            tracing::info!("shutting down");
            // It must not overwrite the final state.
            publishing.abort();
            let _ = publishing.await;
            // Otherwise the other nodes report these workers as stalled.
            if let Err(e) = status_publisher.publish_stopped().await {
                tracing::warn!("could not record the shutdown: {e}");
            }
        }
    }
    Ok(())
}

/// Resolves when the process is asked to stop (Ctrl-C or SIGTERM).
async fn shutdown_signal() {
    let interrupt = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut s) => drop(s.recv().await),
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}

/// Select the cluster coordination layer by `cluster.enabled` (spec T016).
///
/// * disabled (default) ⇒ the [`PermanentLeader`] shim; no node, no RPC server.
/// * enabled ⇒ start the openraft [`RaftNode`], spawn its authenticated RPC
///   server on `cluster.bind`, bootstrap membership (idempotent), and return its
///   [`Leadership`] handle. The returned `RaftNode` must be kept alive.
async fn build_leadership(cfg: &Config) -> anyhow::Result<(Arc<dyn Leadership>, Option<RaftNode>)> {
    if !cfg.cluster.enabled {
        let node_id = if cfg.cluster.node_id.trim().is_empty() {
            "iris-1".to_string()
        } else {
            cfg.cluster.node_id.clone()
        };
        let shim: Arc<dyn Leadership> = Arc::new(PermanentLeader::new(node_id));
        return Ok((shim, None));
    }

    let node = RaftNode::start(&cfg.cluster).await?;

    // Serve node-to-node Raft RPC (append-entries/vote/snapshot), HMAC-authenticated.
    let router = node.rpc_router();
    let bind = listen::normalize(&cfg.cluster.bind);
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!("cluster Raft RPC listening on {bind}");
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, router).await {
            tracing::error!("cluster RPC server stopped: {e}");
        }
    });

    // Bootstrap the configured membership (idempotent — a no-op once formed).
    node.initialize().await?;

    let leadership = node.leadership();
    Ok((leadership, Some(node)))
}

/// Build this node's registration from local config (003 US2, T024, FR-011).
/// Facts only — no operator intent. Listeners get a stable generated id.
fn build_node_registration(cfg: &Config, node_id: &str) -> iris_core::NodeRegistration {
    let id = &cfg.cluster.identity;
    let listeners = id
        .listeners
        .iter()
        .map(|l| iris_core::entity::Listener {
            id: uuid::Uuid::new_v4(),
            name: if l.name.is_empty() {
                format!("{}:{}", l.bind, l.port)
            } else {
                l.name.clone()
            },
            kind: if l.kind.is_empty() {
                "inbound-mx".into()
            } else {
                l.kind.clone()
            },
            bind: l.bind.clone(),
            port: i32::from(l.port),
            hostname: l.hostname.clone(),
            relay_allowlist: l.relay_allowlist.clone(),
            tls_enabled: l.tls_enabled,
            tls_cert_path: l.tls_cert_path.clone(),
            tls_key_path: l.tls_key_path.clone(),
            require_auth: l.require_auth,
            max_message_size: l.max_message_size,
            allowed_from_domains: l.allowed_from_domains.clone(),
            node_id: None,
            enabled: l.enabled,
        })
        .collect();
    iris_core::NodeRegistration {
        node_id: node_id.to_string(),
        listeners,
        hostname: id.hostname.clone(),
        spool_data_path: id.spool_data_path.clone(),
        spool_meta_path: id.spool_meta_path.clone(),
        owned_egress_ips: id.owned_egress_ips.clone(),
        proxy_endpoint: if id.proxy_endpoint.is_empty() {
            None
        } else {
            Some(id.proxy_endpoint.clone())
        },
        policy_format_supported: i32::try_from(iris_core::CURRENT_POLICY_FORMAT)
            .unwrap_or(i32::MAX),
    }
}

/// Build the secret cipher from the configured hex key, falling back to a fixed
/// dev key only under `dev_bypass` (config validation forbids an empty key
/// otherwise).
fn build_cipher(cfg: &Config) -> anyhow::Result<Cipher> {
    let hex = if cfg.auth.secret_key.trim().is_empty() && cfg.auth.dev_bypass {
        tracing::warn!("auth.dev_bypass: using an insecure built-in secret key (dev only)");
        DEV_SECRET_KEY_HEX
    } else {
        cfg.auth.secret_key.trim()
    };
    Ok(Cipher::from_hex_key(hex)?)
}

fn parse_config_arg() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--config" || a == "-config" {
            return args.next();
        }
        if let Some(v) = a.strip_prefix("--config=") {
            return Some(v.to_string());
        }
    }
    None
}

/// Normalize a `":8080"`-style bind into a concrete socket address.
fn init_tracing(level: &str) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(format!(
            "iris={level},iris_api={level},iris_db={level},tower_http={level}"
        ))
    });
    tracing_subscriber::fmt().with_env_filter(filter).init();
}
