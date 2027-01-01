//! Shared harness for the DB-backed contract tests. Builds the real router over
//! an isolated test schema (migrations + seeded roles applied), so tests drive
//! the actual handlers, RBAC, and persistence.

#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use iris_api::{build_router, AppState, Services};
use iris_auth::AuthService;
use iris_db::{
    PgAuditRepository, PgBounceRuleRepository, PgCertificateRepository, PgClassificationRepository,
    PgConfigStateRepository, PgDashboardRepository, PgDkimRepository, PgDmarcRepository,
    PgDsnRepository, PgEventProcessorRepository, PgFeedbackRepository, PgGlobalSettingsRepository,
    PgInboundRepository, PgInjectionRepository, PgMailRepository, PgMonitorRepository,
    PgMonitoringRepository, PgNodeRegistryRepository, PgNotificationRepository,
    PgOutboundRepository, PgRetentionRepository, PgRoleRepository, PgRspamdRepository,
    PgSuppressionRepository, PgTlsPolicyRepository, PgUserRepository, PgWorkerErrorRepository,
};
use iris_mta::StubMta;
use iris_policy::PolicyService;
use iris_secrets::Cipher;
use iris_testkit::TestDb;
use serde_json::Value;
use tower::ServiceExt;

pub const VERP_SECRET: &str = "test-verp-secret";
pub const SESSION_SECRET: &str = "contract-test-session-secret";
pub const OWNER_EMAIL: &str = "owner@example.com";
pub const OWNER_PASSWORD: &str = "correct horse battery staple"; // >= 12 chars

pub async fn storage_available() -> bool {
    iris_testkit::postgres_available().await
}

#[allow(missing_debug_implementations)]
pub struct Harness {
    pub db: TestDb,
    pub app: Router,
    /// What the injection port serves.
    pub injection_app: Router,
    pub auth: Arc<AuthService>,
    /// Without records at first.
    pub dns: Arc<iris_testkit::FakeDns>,
    /// One server at first (spec 032).
    pub database: tokio::sync::watch::Sender<iris_core::database_state::DatabaseState>,
    pub valkey: tokio::sync::watch::Sender<iris_core::valkey_state::ValkeyState>,
    streams: Arc<std::sync::Mutex<StreamsResult>>,
}

type StreamsResult = iris_core::DomainResult<Vec<iris_api::StreamStatus>>;

impl Harness {
    /// Build the harness with the default single-node (permanent-leader) shim,
    /// or `None` if Postgres is unreachable (skip the test).
    pub async fn setup() -> Option<Self> {
        Self::setup_with_leadership(std::sync::Arc::new(iris_cluster::PermanentLeader::new(
            "iris-test",
        )))
        .await
    }

    /// Cluster-mode harness: the shim leader plus a populated node registry, so
    /// the 003 node-registration endpoint and per-node status are exercisable.
    /// `cluster_enabled` stays false (config apply keeps the inline single-node
    /// path), so only the registry-backed endpoints see a difference.
    pub async fn setup_cluster() -> Option<Self> {
        Self::setup_inner(
            std::sync::Arc::new(iris_cluster::PermanentLeader::new("iris-test")),
            true,
            |_| {},
        )
        .await
    }

    /// Cluster-mode harness with a specific leadership view (e.g. a follower).
    pub async fn setup_cluster_with_leadership(
        leadership: std::sync::Arc<dyn iris_cluster::Leadership>,
    ) -> Option<Self> {
        Self::setup_inner(leadership, true, |_| {}).await
    }

    /// Build the harness with a specific [`Leadership`] (for cluster/fencing
    /// tests that need a non-leader view). Production single-node shape: no node
    /// registry (FR-028 parity).
    pub async fn setup_with_leadership(
        leadership: std::sync::Arc<dyn iris_cluster::Leadership>,
    ) -> Option<Self> {
        Self::setup_inner(leadership, false, |_| {}).await
    }

    /// The default harness with some services replaced.
    pub async fn setup_with(adjust: impl FnOnce(&mut Services)) -> Option<Self> {
        let leadership = std::sync::Arc::new(iris_cluster::PermanentLeader::new("iris-test"));
        Self::setup_inner(leadership, false, adjust).await
    }

    async fn setup_inner(
        leadership: std::sync::Arc<dyn iris_cluster::Leadership>,
        with_registry: bool,
        adjust: impl FnOnce(&mut Services),
    ) -> Option<Self> {
        if !storage_available().await {
            eprintln!("skipping: Postgres not reachable (run docker compose up)");
            return None;
        }
        let db = TestDb::new().await;
        let pool = db.pool().clone();

        let users = Arc::new(PgUserRepository::new(pool.clone()));
        let roles = Arc::new(PgRoleRepository::new(pool.clone()));
        let audit = Arc::new(iris_api::KeyAudit(Arc::new(PgAuditRepository::new(
            pool.clone(),
        ))));
        let outbound = Arc::new(PgOutboundRepository::new(pool.clone()));
        let config_state = Arc::new(PgConfigStateRepository::new(pool.clone()));
        let mail = Arc::new(PgMailRepository::new(pool.clone()));
        let ingest = Arc::new(iris_db::PgIngestRepository::new(pool.clone(), None));
        let worker_errors = Arc::new(PgWorkerErrorRepository::new(pool.clone()));
        let dkim = Arc::new(PgDkimRepository::new(pool.clone()));
        let suppressions = Arc::new(PgSuppressionRepository::new(pool.clone(), None));
        let tls = Arc::new(PgTlsPolicyRepository::new(pool.clone()));
        let bounces = Arc::new(PgBounceRuleRepository::new(pool.clone()));
        let causes = Arc::new(iris_db::PgCausePolicyRepository::new(pool.clone()));
        let feedback = Arc::new(PgFeedbackRepository::new(pool.clone()));
        let dmarc = Arc::new(PgDmarcRepository::new(pool.clone()));
        let inbound = Arc::new(PgInboundRepository::new(pool.clone()));
        let rspamd = Arc::new(PgRspamdRepository::new(pool.clone()));
        let monitoring = Arc::new(PgMonitoringRepository::new(pool.clone()));
        let mailbox_fetcher = Arc::new(iris_monitoring::StubFetcher::new());
        let cipher = Cipher::from_bytes(&[7u8; 32]).unwrap();
        let auth = Arc::new(AuthService::new(
            users.clone(),
            roles.clone(),
            audit.clone(),
            cipher,
            SESSION_SECRET.to_string(),
            Duration::from_secs(3600),
        ));
        let mta: Arc<dyn iris_mta::MtaAdapter> = Arc::new(StubMta::new("/tmp/iris-test.lua", true));
        let policy = Arc::new(
            PolicyService::new(
                Arc::new(iris_db::PgConfigCatalogRepository::new(pool.clone())),
                config_state,
                audit.clone(),
                mta.clone(),
            )
            .with_cluster(with_registry)
            .with_suppression_redis(
                if with_registry {
                    "redis://127.0.0.1:1/0"
                } else {
                    ""
                },
                false,
            )
            .with_log_hook_url("http://127.0.0.1:1/log"),
        );

        let global_settings = Arc::new(PgGlobalSettingsRepository::new(pool.clone()));
        let classifications = Arc::new(PgClassificationRepository::new(pool.clone()));
        let event_processors = Arc::new(PgEventProcessorRepository::new(pool.clone()));
        let retention = Arc::new(PgRetentionRepository::new(pool.clone()));
        let monitor = Arc::new(PgMonitorRepository::new(pool.clone()));
        let dashboard = Arc::new(PgDashboardRepository::new(pool.clone()));
        let notifier = Arc::new(iris_notify::LiveNotifier {
            allow_http: true,
            allow_private: true,
            ..Default::default()
        });
        let injection = Arc::new(PgInjectionRepository::new(pool.clone()));

        let streams = Arc::new(std::sync::Mutex::new(Ok(Vec::new())));
        let domain_health = Arc::new(iris_db::PgDomainHealthRepository::new(pool.clone()));
        let dns = Arc::new(iris_testkit::FakeDns::default());
        let ip_health = Arc::new(iris_db::PgIpHealthRepository::new(pool.clone()));
        let database = tokio::sync::watch::Sender::default();
        let valkey =
            tokio::sync::watch::Sender::new(iris_core::valkey_state::ValkeyState::default());
        let mut services = Services {
            warmups: Arc::new(iris_db::PgWarmupRepository::new(pool.clone())),
            policy_tests: Arc::new(iris_db::PgPolicyTestRepository::new(pool.clone())),
            ip_checks: Arc::new(iris_workers::IpHealthJob::new(
                ip_health.clone(),
                Arc::new(iris_api::Blocklists::new(vec![], Arc::new(NoDns))),
                dns.clone(),
            )),
            ip_health,
            dkim_rotations: Arc::new(iris_db::PgDkimRotationRepository::new(pool.clone())),
            domain_checker: Arc::new(iris_workers::DomainChecker::new(
                dkim.clone(),
                outbound.clone(),
                domain_health.clone(),
                dns.clone(),
            )),
            domain_health,
            auth: auth.clone(),
            users,
            roles,
            audit,
            outbound,
            policy,
            mail,
            messages: Arc::new(iris_db::PgMessageRepository::new(pool.clone())),
            analytics: Arc::new(iris_db::PgAnalyticsRepository::new(pool.clone())),
            database: database.subscribe(),
            valkey: valkey.subscribe(),
            node_services: Arc::new(iris_db::PgNodeServicesRepository::new(pool.clone())),
            api_keys: Arc::new(iris_db::PgApiKeyRepository::new(pool.clone())),
            proxy_routes: Arc::new(iris_db::PgProxyRouteRepository::new(pool.clone())),
            queues: Arc::new(iris_db::PgQueueRepository::new(pool.clone())),
            queue_moves: Arc::new(iris_db::PgQueueMoveRepository::new(pool.clone())),
            return_address_keys: iris_workers::ReturnAddressKeys::configured(Some(
                iris_core::VerpKey::new(VERP_SECRET, 16),
            )),
            ingest,
            worker_errors,
            worker_status: Arc::new(iris_db::PgWorkerStatusRepository::new(pool.clone())),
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
            retention,
            monitor,
            certificates: Arc::new(PgCertificateRepository::new(pool.clone())),
            notifications: Arc::new(PgNotificationRepository::new(pool.clone())),
            alerts: Arc::new(iris_db::PgAlertRepository::new(pool.clone())),
            dashboard,
            mta,
            notifier,
            submitter: Arc::new(iris_mta::StubSubmitter),
            blocklists: Arc::new(iris_api::Blocklists::new(vec![], Arc::new(NoDns))),
            integrations: iris_core::IntegrationSettings {
                mail_server_simulated: true,
                ..Default::default()
            },
            certificate_dir: "/tls".into(),
            cloudflare_api_url: "http://127.0.0.1:1".into(),
            injection,
            idempotence: Arc::new(MemoryKeys::default()),
            injection_address: None,
            leadership,
            config_epoch: std::sync::Arc::new(iris_db::PgEpochStore::new(pool.clone())),
            buffer_probe: std::sync::Arc::new(FakeBufferProbe(streams.clone())),
            // Cluster-mode harness (`with_registry`) runs the clustered apply path
            // (apply-as-publish) with a populated registry; the default harness
            // mirrors production single-node (FR-028 parity): clustering off, no
            // registry, inline apply.
            cluster_enabled: with_registry,
            node_registry: if with_registry {
                Some(std::sync::Arc::new(PgNodeRegistryRepository::new(
                    pool.clone(),
                )))
            } else {
                None
            },
            maintenance: Arc::new(iris_db::PgDeploymentRepository::new(pool.clone())),
            deployments: Arc::new(iris_db::PgDeploymentRepository::new(pool.clone())),
            traffic: Arc::default(),
            config_kick: None,
        };
        adjust(&mut services);
        let state = AppState::with_services(SESSION_SECRET.to_string(), false, services);
        let injection_app = iris_api::build_injection_router(state.clone());
        let app = build_router(state);
        Some(Self {
            db,
            app,
            injection_app,
            auth,
            dns,
            database,
            valkey,
            streams,
        })
    }

    /// What reading the event streams returns from now on.
    pub fn set_streams(&self, streams: StreamsResult) {
        *self.streams.lock().unwrap() = streams;
    }

    /// A session of a new user with only `role`. Needs an owner to exist.
    pub async fn token_for_role(&self, role: &str) -> String {
        let owner = self.owner_token().await;
        let email = format!("{role}@example.com");
        let user =
            serde_json::json!({ "email": email, "password": OWNER_PASSWORD, "roles": [role] });
        self.request("POST", "/api/v1/users", Some(&owner), Some(user))
            .await;
        match self.auth.login(&email, OWNER_PASSWORD).await.unwrap() {
            iris_auth::LoginResult::Complete { token } => token,
            iris_auth::LoginResult::MfaRequired { .. } => unreachable!(),
        }
    }

    /// A session of a user who may only do `permission`.
    pub async fn token_with(&self, permission: &str) -> String {
        self.exec(&format!(
            "WITH r AS (INSERT INTO roles (name) VALUES ('only {permission}') RETURNING id)
             INSERT INTO role_permissions SELECT id, '{permission}' FROM r"
        ))
        .await;
        self.token_for_role(&format!("only {permission}")).await
    }

    /// Run a raw SQL statement against the test schema (seed helper).
    pub async fn exec(&self, sql: &str) {
        sqlx::query(sql)
            .execute(self.db.pool())
            .await
            .expect("exec seed sql");
    }

    /// Bootstrap the owner and return a completed session token (no MFA).
    pub async fn owner_token(&self) -> String {
        self.auth
            .ensure_bootstrap_owner(OWNER_EMAIL, OWNER_PASSWORD)
            .await
            .expect("bootstrap owner");
        match self
            .auth
            .login(OWNER_EMAIL, OWNER_PASSWORD)
            .await
            .expect("login")
        {
            iris_auth::LoginResult::Complete { token } => token,
            iris_auth::LoginResult::MfaRequired { .. } => panic!("owner should not require MFA"),
        }
    }

    /// A string is sent as it is, anything else as JSON. An answer that is no JSON is
    /// returned as a string.
    pub async fn request(
        &self,
        method: &str,
        uri: &str,
        bearer: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(t) = bearer {
            builder = builder.header("authorization", format!("Bearer {t}"));
        }
        let req = if let Some(Value::String(raw)) = body {
            builder.body(Body::from(raw)).unwrap()
        } else if let Some(b) = body {
            builder
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&b).unwrap()))
                .unwrap()
        } else {
            builder.body(Body::empty()).unwrap()
        };

        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        let json = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| String::from_utf8_lossy(&bytes).into())
        };
        assert_admin_shape(method, uri, status, &json);
        (status, json)
    }
}

/// Used keys, without Valkey.
#[derive(Debug, Default)]
pub struct MemoryKeys(std::sync::Mutex<std::collections::HashMap<String, Option<bool>>>);

#[async_trait::async_trait]
impl iris_core::idempotence::IdempotenceStore for MemoryKeys {
    async fn claim(
        &self,
        credential: uuid::Uuid,
        key: &str,
    ) -> iris_core::DomainResult<iris_core::idempotence::Claim> {
        use iris_core::idempotence::{Claim, Ticket};
        let entry = format!("{credential}{key}");
        let mut known = self.0.lock().unwrap();
        Ok(match known.get(&entry) {
            Some(Some(true)) => Claim::Done,
            Some(_) => Claim::Busy,
            None => {
                known.insert(entry.clone(), None);
                Claim::Granted(Ticket {
                    entry,
                    owner: uuid::Uuid::nil(),
                })
            }
        })
    }

    async fn settle(
        &self,
        ticket: &iris_core::idempotence::Ticket,
        settlement: iris_core::idempotence::Settlement,
    ) -> iris_core::DomainResult<()> {
        use iris_core::idempotence::Settlement;
        let mut known = self.0.lock().unwrap();
        match settlement {
            Settlement::Free => known.remove(&ticket.entry),
            other => known.insert(ticket.entry.clone(), Some(other == Settlement::Done)),
        };
        Ok(())
    }
}

/// An event buffer without events, whose streams a test can set.
struct FakeBufferProbe(Arc<std::sync::Mutex<StreamsResult>>);

#[async_trait::async_trait]
impl iris_api::BufferProbe for FakeBufferProbe {
    async fn streams(&self) -> StreamsResult {
        self.0.lock().unwrap().clone()
    }
    async fn status(&self) -> iris_api::BufferStatus {
        iris_api::BufferStatus {
            pending_count: 0,
            oldest_pending_age_seconds: None,
            postgres_reachable: true,
        }
    }
}

/// Tests must not depend on the network.
struct NoDns;

#[async_trait::async_trait]
impl iris_api::AddressLookup for NoDns {
    async fn addresses(&self, _: &str) -> iris_core::DomainResult<Vec<std::net::IpAddr>> {
        Err(iris_core::DomainError::dependency("no DNS in tests"))
    }
}

/// Test claims for permission-only requests that must stop before a repository call.
pub fn limited_session(permissions: &[&str]) -> String {
    let claims = iris_auth::SessionClaims::new(
        "00000000-0000-0000-0000-000000000001",
        "limited@example.test",
        vec![],
        permissions.iter().map(|p| p.to_string()).collect(),
        true,
        Duration::from_secs(60),
    );
    iris_auth::issue(SESSION_SECRET, &claims).unwrap()
}

impl Harness {
    /// Check public audit rows without logging the content of sensitive values on failure.
    pub async fn assert_audit(&self, owner: &str, action: &str, success: bool, secrets: &[&str]) {
        let (status, log) = self
            .request("GET", "/api/v1/audit", Some(owner), None)
            .await;
        assert_eq!(status, 200);
        let rows = log["data"].as_array().unwrap();
        assert!(
            rows.iter()
                .any(|row| row["action"] == action && row["success"] == success),
            "missing audit event {action} with success={success}"
        );
        let text = log.to_string();
        let stored: Vec<Value> = sqlx::query_scalar("SELECT detail FROM audit_entries")
            .fetch_all(self.db.pool())
            .await
            .unwrap();
        let detail = Value::Array(stored).to_string();
        assert!(
            secrets
                .iter()
                .all(|secret| !text.contains(secret) && !detail.contains(secret)),
            "audit stored or exposed a test secret"
        );
    }
}

/// Check the subset of OpenAPI 3.1 used by the inline admin response schemas.
pub fn matches_schema(schema: &Value, value: &Value) -> bool {
    let kind = &schema["type"];
    if let Some(alternatives) = kind.as_array() {
        return alternatives
            .iter()
            .any(|t| matches_schema(&serde_json::json!({"type":t}), value));
    }
    match kind.as_str() {
        Some("object") => {
            let Some(object) = value.as_object() else {
                return false;
            };
            let present = schema["required"].as_array().is_none_or(|fields| {
                fields
                    .iter()
                    .all(|key| object.contains_key(key.as_str().unwrap()))
            });
            present
                && object.iter().all(|(key, item)| {
                    schema["properties"]
                        .get(key)
                        .is_none_or(|field| matches_schema(field, item))
                })
        }
        Some("array") => value.as_array().is_some_and(|items| {
            items
                .iter()
                .all(|item| matches_schema(&schema["items"], item))
        }),
        Some("string") => value.is_string(),
        Some("integer") => value.is_i64() || value.is_u64(),
        Some("number") => value.is_number(),
        Some("null") => value.is_null(),
        Some("boolean") => value.is_boolean(),
        None => schema.is_object(),
        Some(other) => panic!("unsupported admin response type {other}"),
    }
}

/// Apply the same served contract to the real results exercised by domain tests.
fn assert_admin_shape(method: &str, uri: &str, status: StatusCode, body: &Value) {
    use utoipa::OpenApi;
    static DOC: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    if !status.is_success() {
        return;
    }
    let doc =
        DOC.get_or_init(|| serde_json::to_value(iris_api::routes::ApiDoc::openapi()).unwrap());
    let path = uri
        .split('?')
        .next()
        .unwrap()
        .split('/')
        .map(|part| {
            if uuid::Uuid::try_parse(part).is_ok() {
                "{id}"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/");
    let op = &doc["paths"][&path][method.to_lowercase()];
    if op.get("x-permission").is_none() {
        return;
    }
    let reply = &op["responses"][status.as_str()];
    assert!(
        reply.is_object(),
        "undocumented status {status} for {method} {path}"
    );
    if status == StatusCode::NO_CONTENT {
        assert!(body.is_null(), "unexpected body for {method} {path}");
    } else {
        let schema = &reply["content"]["application/json"]["schema"];
        assert!(
            matches_schema(schema, body),
            "response disagrees with OpenAPI for {method} {path}"
        );
    }
}
