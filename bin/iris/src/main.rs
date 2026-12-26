//! iris — the control-plane binary (T031). Loads config, applies migrations,
//! builds the API router and the worker supervisor, and serves HTTP.
//!
//! Domain handlers and the 13 concrete workers are registered per user story;
//! this wires the foundation so the process boots in stub mode.

use std::sync::Arc;
use std::time::Duration;

use iris_api::{build_router, AppState, Services};
use iris_auth::AuthService;
use iris_cluster::{Leadership, PermanentLeader, RaftNode};
use iris_config::Config;
use iris_db::{
    PgAcmeRepository, PgAuditRepository, PgBounceRepository, PgClassificationRepository,
    PgConfigStateRepository, PgDashboardRepository, PgDkimRepository, PgDmarcRepository,
    PgEventProcessorRepository, PgFeedbackRepository, PgGlobalSettingsRepository,
    PgInboundRepository, PgInjectionRepository, PgMailRepository, PgMonitorRepository,
    PgMonitoringRepository, PgNodeRegistryRepository, PgOutboundRepository, PgRetentionRepository,
    PgRoleRepository, PgRspamdRepository, PgSuppressionRepository, PgTlsPolicyRepository,
    PgUserRepository, PgWorkerErrorRepository,
};
use iris_mta::StubMta;
use iris_policy::PolicyService;
use iris_redis::{Consumer, SuppressionCache};
use iris_secrets::Cipher;
use iris_workers::{
    ConfigReconciler, DbErrorSink, DsnIngestor, DsnWorker, IngestSettings, LogIngestor,
    LogStreamWorker, MailEventSink, Supervisor,
};
use tracing_subscriber::EnvFilter;

mod doctor;

/// A fixed, well-known AES key used ONLY when `auth.dev_bypass` is set and no
/// real key is configured — never in production (config validation requires a
/// real key otherwise).
const DEV_SECRET_KEY_HEX: &str = "00000000000000000000000000000000000000000000000000000000000000de";

/// How often the cluster config-reconcile worker polls `config_state` for a new
/// published epoch (the correctness backstop; a Valkey kick triggers sooner).
const CONFIG_RECONCILE_INTERVAL_SECS: u64 = 5;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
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
    let pool = iris_db::connect(
        &cfg.data.database.dsn,
        cfg.data.database.max_conns,
        cfg.data.database.min_conns,
        cfg.data.database.conn_max_lifetime,
    )
    .await?;
    if cfg.data.database.migrate_on_start {
        iris_db::run_migrations(&pool).await?;
    }

    // Repositories + secret cipher.
    let users = Arc::new(PgUserRepository::new(pool.clone()));
    let roles = Arc::new(PgRoleRepository::new(pool.clone()));
    let audit = Arc::new(PgAuditRepository::new(pool.clone()));
    let outbound = Arc::new(PgOutboundRepository::new(pool.clone()));
    let config_state = Arc::new(PgConfigStateRepository::new(pool.clone()));
    let mail = Arc::new(PgMailRepository::new(pool.clone()));
    let worker_errors = Arc::new(PgWorkerErrorRepository::new(pool.clone()));
    // Deliverability repositories. The suppression cache is best-effort: without
    // Redis the DB mirror is authoritative.
    let supp_cache = match redis_connect(&cfg).await {
        Ok(conn) => Some(SuppressionCache::new(conn)),
        Err(e) => {
            tracing::warn!("suppression cache disabled: redis unavailable ({e})");
            None
        }
    };
    let dkim = Arc::new(PgDkimRepository::new(pool.clone()));
    let suppressions = Arc::new(PgSuppressionRepository::new(pool.clone(), supp_cache));
    let tls = Arc::new(PgTlsPolicyRepository::new(pool.clone()));
    let bounces = Arc::new(PgBounceRepository::new(pool.clone()));
    // Clones for the DSN stream worker (spec 004 US1); the originals move into
    // the service registry below.
    let dsn_bounces = bounces.clone();
    let dsn_suppressions = suppressions.clone();
    let feedback = Arc::new(PgFeedbackRepository::new(pool.clone()));
    let dmarc = Arc::new(PgDmarcRepository::new(pool.clone()));
    let inbound = Arc::new(PgInboundRepository::new(pool.clone()));
    // Plain (uncached) injection repo for config assembly + credential materialization
    // (the apply/reconcile read path, not the hot /inject path which uses the cache
    // built below). Only reads usernames + encrypted passwords at apply time.
    let injection_for_policy: Arc<dyn iris_core::repo::InjectionRepository> =
        Arc::new(PgInjectionRepository::new(pool.clone()));
    let rspamd = Arc::new(PgRspamdRepository::new(pool.clone()));
    let monitoring = Arc::new(PgMonitoringRepository::new(pool.clone()));
    let mailbox_fetcher = Arc::new(iris_monitoring::StubFetcher::new());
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

    // Policy service MTA adapter: the in-memory stub by default, or the live
    // `kumod` driver (writes the policy file + runs the reload/restart hooks)
    // when `kumomta.stub = false`.
    let mta: Arc<dyn iris_mta::MtaAdapter> = if cfg.kumomta.stub {
        let has_restart_hook =
            !cfg.kumomta.restart_command.is_empty() || !cfg.kumomta.restart_url.is_empty();
        Arc::new(StubMta::new(
            cfg.kumomta.config_path.clone(),
            has_restart_hook,
        ))
    } else {
        Arc::new(
            iris_mta::LiveKumoMta::new(
                cfg.kumomta.config_path.clone(),
                iris_mta::Hook {
                    url: cfg.kumomta.reload_url.clone(),
                    command: cfg.kumomta.reload_command.clone(),
                },
                iris_mta::Hook {
                    url: cfg.kumomta.restart_url.clone(),
                    command: cfg.kumomta.restart_command.clone(),
                },
            )
            // kumod's HTTP admin listener (where /metrics lives) — used to list
            // per-route scheduled queues on the Operations console.
            .with_admin_url(cfg.kumomta.base_url.clone()),
        )
    };
    let mut policy_service = PolicyService::new(
        outbound.clone(),
        config_state.clone(),
        audit.clone(),
        mta.clone(),
    )
    .with_deliverability(dkim.clone(), tls.clone())
    .with_inbound(inbound.clone())
    .with_injection(injection_for_policy.clone())
    .with_log_hook_url(cfg.kumomta.log_hook_url.clone())
    .with_rspamd_url(if cfg.rspamd.stub {
        String::new()
    } else {
        cfg.rspamd.base_url.clone()
    })
    // kumod reads the suppression list from the same Valkey iris's
    // SuppressionCache writes to (a cluster bootstraps from one seed node).
    .with_suppression_redis(
        if cfg.data.redis.cluster {
            redis_cluster_nodes(&cfg)
                .into_iter()
                .next()
                .unwrap_or_default()
        } else {
            redis_url(&cfg)
        },
        cfg.data.redis.cluster,
    )
    // 004 US1: outbound VERP return-path rewrite + bounce capture. Disabled
    // config renders no VERP policy.
    .with_verp(cfg.verp.to_resolved())
    // 004 US2: mass-mailing throughput tuning. All-default renders nothing.
    .with_egress_tuning(
        cfg.throughput.cluster_throttles && cfg.cluster.enabled,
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

    let global_settings = Arc::new(PgGlobalSettingsRepository::new(pool.clone()));
    let classifications = Arc::new(PgClassificationRepository::new(pool.clone()));
    let event_processors = Arc::new(PgEventProcessorRepository::new(pool.clone()));
    let retention = Arc::new(PgRetentionRepository::new(pool.clone()));
    let monitor = Arc::new(PgMonitorRepository::new(pool.clone()));
    let acme = Arc::new(PgAcmeRepository::new(pool.clone()));
    let dashboard = Arc::new(PgDashboardRepository::new(pool.clone()));
    let cert_manager = Arc::new(iris_acme::StubCertManager::default());
    let notifier = Arc::new(iris_core::StubNotifier::new());
    // Injection auth is wrapped in a Valkey write-through cache so the `/inject`
    // hot path authenticates without a synchronous Postgres read — injection keeps
    // working for known credentials during a Postgres outage (US1 / research D6).
    // If Redis is unavailable we fall back to the bare Postgres repo (unchanged).
    let injection: Arc<dyn iris_core::repo::InjectionRepository> = {
        let pg = Arc::new(PgInjectionRepository::new(pool.clone()));
        match redis_connect(&cfg).await {
            Ok(conn) => Arc::new(iris_api::CachingInjectionRepository::new(
                pg,
                Arc::new(iris_redis::RedisInjectionAuthCache::new(conn)),
            )),
            Err(e) => {
                tracing::warn!("injection auth cache disabled: redis unavailable ({e})");
                pg
            }
        }
    };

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

    // Config-kick publisher (003 US1): announces a new published epoch so peers
    // reconcile promptly. Cluster-only and best-effort — absent/failed, nodes
    // still converge on the periodic reconcile tick.
    let config_kick: Option<Arc<dyn iris_api::ConfigKicker>> = if cfg.cluster.enabled {
        match redis_connect(&cfg).await {
            Ok(conn) => {
                Some(Arc::new(RedisConfigKicker { conn }) as Arc<dyn iris_api::ConfigKicker>)
            }
            Err(e) => {
                tracing::warn!("config kick disabled: redis unavailable ({e})");
                None
            }
        }
    } else {
        None
    };

    // Worker supervisor: failures persist to the worker_error_logs hypertable.
    let supervisor = Supervisor::new(
        Arc::new(DbErrorSink::new(worker_errors.clone())),
        Duration::from_secs(1),
    );

    // API.
    let services = Services {
        auth,
        users,
        roles,
        audit,
        outbound,
        policy,
        mail: mail.clone(),
        worker_errors,
        dkim,
        suppressions,
        tls,
        bounces,
        feedback,
        dmarc,
        inbound,
        rspamd,
        monitoring,
        mailbox_fetcher,
        global_settings,
        classifications,
        event_processors,
        retention,
        monitor,
        acme,
        dashboard,
        mta,
        cert_manager,
        notifier,
        injection,
        leadership: leadership.clone(),
        config_epoch: Arc::new(iris_db::PgEpochStore::new(pool.clone())),
        buffer_probe: Arc::new(ClusterBufferProbe {
            conn: redis_connect(&cfg).await.ok(),
            pool: pool.clone(),
        }),
        cluster_enabled: cfg.cluster.enabled,
        node_registry: if cfg.cluster.enabled {
            Some(node_registry.clone() as Arc<dyn iris_core::NodeRegistryRepository>)
        } else {
            None
        },
        config_kick,
    };
    let state = AppState::with_services(
        cfg.auth.session_token_secret.clone(),
        cfg.auth.dev_bypass,
        services,
    );

    // Log-stream worker: ingest KumoMTA logs from Redis → mail_records + live SSE.
    // Best-effort: if Redis is unavailable the control plane still serves.
    spawn_log_stream(&cfg, &supervisor, mail, state.events.clone()).await;

    // DSN stream worker (spec 004 US1): drain `iris.dsn.events` (the stream the
    // generated VERP policy XADDs async bounces to), verify each VERP return-path,
    // and auto-suppress verified hard bounces. Best-effort like log-stream.
    spawn_dsn(&cfg, &supervisor, dsn_bounces, dsn_suppressions).await;

    // Config-propagation reconcile worker (spec 003 US1). Cluster-only: with
    // clustering disabled the leader applies inline and there is nothing to
    // reconcile, so single-node behaviour is unchanged. When enabled, every node
    // (leader included) adopts the published config epoch by rendering its own
    // policy from the shared snapshot + its registered node identity.
    if cfg.cluster.enabled {
        let node_id = leadership.state().node_id.as_str().to_string();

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
            let url = redis_url(&cfg);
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

    let app = build_router(state);

    let addr = normalize_addr(&cfg.server.http.addr);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("HTTP listening on {addr}");
    axum_serve(listener, app).await?;
    Ok(())
}

async fn axum_serve(listener: tokio::net::TcpListener, app: axum::Router) -> std::io::Result<()> {
    axum::serve(listener, app).await
}

/// Bridges ingested mail-record events to the SSE broadcast topic.
struct SseMailSink {
    events: tokio::sync::broadcast::Sender<String>,
}

impl MailEventSink for SseMailSink {
    fn publish(&self, json: String) {
        let _ = self.events.send(json);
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
    let bind = normalize_addr(&cfg.cluster.bind);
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

/// Build a Redis connection URL from the configured address/password/db.
/// Event-buffer probe (T028): Postgres liveness + the primary ingest stream's
/// pending (unacked) depth. Best-effort — any failure reads as unreachable/zero.
struct ClusterBufferProbe {
    conn: Option<iris_redis::IrisConn>,
    pool: sqlx::PgPool,
}

#[async_trait::async_trait]
impl iris_api::BufferProbe for ClusterBufferProbe {
    async fn status(&self) -> iris_api::BufferStatus {
        let postgres_reachable = sqlx::query("SELECT 1").execute(&self.pool).await.is_ok();
        let backlog = match &self.conn {
            Some(c) => iris_redis::streams::backlog(c, "iris.mail.events", "iris")
                .await
                .unwrap_or_default(),
            None => iris_redis::streams::Backlog::default(),
        };
        iris_api::BufferStatus {
            pending_count: backlog.pending,
            oldest_pending_age_seconds: backlog.oldest_age_secs,
            postgres_reachable,
        }
    }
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

/// Valkey-backed config-kick publisher (003 US1). Best-effort: a publish failure
/// is logged and swallowed, since the periodic reconcile is the backstop.
#[derive(Debug)]
struct RedisConfigKicker {
    conn: iris_redis::IrisConn,
}

#[async_trait::async_trait]
impl iris_api::ConfigKicker for RedisConfigKicker {
    async fn kick(&self, epoch: i64) {
        let mut conn = self.conn.clone();
        if let Err(e) = iris_redis::publish_config_kick(&mut conn, epoch).await {
            tracing::warn!(epoch, error = %e, "config kick publish failed; peers will reconcile on the next tick");
        }
    }
}

fn redis_url(cfg: &Config) -> String {
    let r = &cfg.data.redis;
    if !cfg.kumomta.log_stream_redis_url.is_empty() {
        return cfg.kumomta.log_stream_redis_url.clone();
    }
    if r.password.is_empty() {
        format!("redis://{}/{}", r.addr, r.db)
    } else {
        format!("redis://:{}@{}/{}", r.password, r.addr, r.db)
    }
}

/// Build the seed node URLs for cluster mode: `addr` is a comma-separated list
/// of `host:port` entries. Cluster uses a single keyspace (db 0), so no db
/// suffix is appended.
fn redis_cluster_nodes(cfg: &Config) -> Vec<String> {
    let r = &cfg.data.redis;
    r.addr
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|host| {
            if r.password.is_empty() {
                format!("redis://{host}")
            } else {
                format!("redis://:{}@{host}", r.password)
            }
        })
        .collect()
}

/// Connect to Redis honouring the configured mode: single-node (default) or
/// Redis/Valkey Cluster when `data.redis.cluster` is set.
async fn redis_connect(cfg: &Config) -> Result<iris_redis::IrisConn, iris_core::DomainError> {
    if cfg.data.redis.cluster {
        iris_redis::connect_cluster(redis_cluster_nodes(cfg)).await
    } else {
        iris_redis::connect(&redis_url(cfg)).await
    }
}

/// Spawn the supervised log-stream worker. Best-effort: logs and returns if
/// Redis cannot be reached, so a stub deployment still serves the API.
async fn spawn_log_stream(
    cfg: &Config,
    supervisor: &Supervisor,
    mail: Arc<PgMailRepository>,
    events: tokio::sync::broadcast::Sender<String>,
) {
    let conn = match redis_connect(cfg).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("log-stream worker disabled: redis unavailable ({e})");
            return;
        }
    };
    let consumer_name = if cfg.data.redis.consumer_name.is_empty() {
        "iris-1".to_string()
    } else {
        cfg.data.redis.consumer_name.clone()
    };
    let consumer =
        match Consumer::connect(conn.clone(), "iris.mail.events", "iris", consumer_name).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("log-stream worker disabled: consumer group error ({e})");
                return;
            }
        };
    let suppressor = Arc::new(SuppressionCache::new(conn));
    let sink: Arc<dyn MailEventSink> = Arc::new(SseMailSink { events });
    let ingestor = LogIngestor::new(mail, suppressor, IngestSettings::default()).with_events(sink);
    supervisor.spawn(Arc::new(LogStreamWorker::new(consumer, ingestor)));
    tracing::info!("log-stream worker started");
}

/// DSN stream worker (spec 004 US1): consume `iris.dsn.events`, verify each VERP
/// return-path, and auto-suppress verified hard bounces. Best-effort: if Redis is
/// unavailable the control plane still serves. With VERP enabled, a bounce whose
/// return-path does not verify against the secret is recorded but never suppresses
/// (SC-002); with VERP disabled, the legacy recipient-embedded decode is used.
async fn spawn_dsn(
    cfg: &Config,
    supervisor: &Supervisor,
    bounces: Arc<PgBounceRepository>,
    suppressions: Arc<PgSuppressionRepository>,
) {
    let conn = match redis_connect(cfg).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("dsn worker disabled: redis unavailable ({e})");
            return;
        }
    };
    let consumer_name = if cfg.data.redis.consumer_name.is_empty() {
        "iris-1".to_string()
    } else {
        cfg.data.redis.consumer_name.clone()
    };
    let consumer = match Consumer::connect(conn, "iris.dsn.events", "iris", consumer_name).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("dsn worker disabled: consumer group error ({e})");
            return;
        }
    };
    let mut ingestor = DsnIngestor::new(bounces, suppressions, true);
    // The VERP authenticator key is operator-set (FR-008): iris reads it from its
    // own environment to VERIFY incoming bounce return-paths — the same key kumod
    // reads from `IRIS_VERP_SECRET` to GENERATE them. It is never stored in config
    // nor rendered into the policy. Absent key with VERP enabled => bounces are
    // still processed, but the forged-bounce check is off (logged).
    let verp_secret = std::env::var("IRIS_VERP_SECRET")
        .ok()
        .filter(|s| !s.is_empty());
    if cfg.verp.enabled {
        match verp_secret {
            Some(secret) => {
                ingestor = ingestor.with_verp_secret(secret, usize::from(cfg.verp.hmac_len));
            }
            None => tracing::warn!(
                "verp enabled but IRIS_VERP_SECRET is unset; bounce-authenticator \
                 verification is disabled (forged bounces will not be rejected)"
            ),
        }
    }
    supervisor.spawn(Arc::new(DsnWorker::new(consumer, ingestor)));
    tracing::info!(verp = cfg.verp.enabled, "dsn worker started");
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
fn normalize_addr(addr: &str) -> String {
    if let Some(rest) = addr.strip_prefix(':') {
        format!("0.0.0.0:{rest}")
    } else {
        addr.to_string()
    }
}

fn init_tracing(level: &str) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(format!(
            "iris={level},iris_api={level},iris_db={level},tower_http={level}"
        ))
    });
    tracing_subscriber::fmt().with_env_filter(filter).init();
}
