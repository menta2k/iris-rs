//! Runs on every node (spec 022): reports whether KumoMTA is installed here, runs, and loads
//! the policy of Iris, and whether rspamd answers.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::node_services::{NodeServices, NodeServicesRepository, RspamdState};
use iris_core::DomainResult;
use iris_mta::MtaAdapter;

use crate::Job;

const EVERY: Duration = Duration::from_secs(10);
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);

pub struct NodeServicesJob {
    node_id: String,
    mta: Arc<dyn MtaAdapter>,
    /// Empty: the policy does not ask rspamd.
    rspamd_url: String,
    http: reqwest::Client,
    repo: Arc<dyn NodeServicesRepository>,
}

impl std::fmt::Debug for NodeServicesJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeServicesJob")
            .field("node_id", &self.node_id)
            .finish_non_exhaustive()
    }
}

impl NodeServicesJob {
    #[must_use]
    pub fn new(
        node_id: String,
        mta: Arc<dyn MtaAdapter>,
        rspamd_url: &str,
        repo: Arc<dyn NodeServicesRepository>,
    ) -> Self {
        Self {
            node_id,
            mta,
            rspamd_url: rspamd_url.trim().trim_end_matches('/').into(),
            http: reqwest::Client::builder()
                .timeout(ANSWERS_WITHIN)
                .build()
                .unwrap_or_default(),
            repo,
        }
    }

    async fn rspamd(&self) -> RspamdState {
        if self.rspamd_url.is_empty() {
            return RspamdState::default();
        }
        let reply = self
            .http
            .get(format!("{}/ping", self.rspamd_url))
            .send()
            .await;
        let problem = match reply {
            Ok(reply) if reply.status().is_success() => None,
            Ok(reply) => Some(format!("HTTP {}", reply.status().as_u16())),
            // The address may contain a password.
            Err(e) if e.is_timeout() => Some("no answer within 5 seconds".into()),
            Err(e) if e.is_connect() => Some("no connection".into()),
            Err(e) => Some(e.without_url().to_string()),
        };
        RspamdState {
            used: true,
            problem,
        }
    }
}

#[async_trait]
impl Job for NodeServicesJob {
    fn name(&self) -> String {
        "node_services".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    /// Fails only if the database does. A program that is off is the result.
    async fn tick(&self) -> DomainResult<()> {
        let (mta, rspamd) = tokio::join!(self.mta.state(), self.rspamd());
        let state = NodeServices { mta, rspamd };
        self.repo.report(&self.node_id, &state).await
    }
}
