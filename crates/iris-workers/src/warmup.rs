//! Moves warm-ups on, pauses them on bad signals, and tells KumoMTA the current limits
//! (spec 016).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_core::analytics::{AnalyticsRepository, Dimension, StatsFilter, StatsTable};
use iris_core::ip_health::IpHealth;
use iris_core::warmup::{next_step, node_limit, signals_from, Signals};
use iris_core::{
    ConfigHistoryRepository, DomainResult, IpHealthRepository, NodeRegistryRepository,
    WarmupLimits, WarmupRepository, WarmupSchedule, WarmupSource,
};
use serde_json::Value;
use uuid::Uuid;

use crate::Job;

const EVERY: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct WarmupJob {
    pub schedules: Arc<dyn WarmupRepository>,
    pub analytics: Arc<dyn AnalyticsRepository>,
    pub health: Arc<dyn IpHealthRepository>,
    pub applied: Arc<dyn ConfigHistoryRepository>,
    /// `None` without a cluster.
    pub nodes: Option<Arc<dyn NodeRegistryRepository>>,
    pub limits: Arc<dyn WarmupLimits>,
}

impl std::fmt::Debug for WarmupJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WarmupJob").finish_non_exhaustive()
    }
}

/// The warm-ups in a stored snapshot.
#[must_use]
pub fn applied_warmups(snapshot: &Value) -> Vec<WarmupSource> {
    serde_json::from_value(snapshot["warmups"].clone()).unwrap_or_default()
}

/// What is known about the mail of `source`, from a table by source.
#[must_use]
pub fn signals(table: &StatsTable, health: Option<&IpHealth>, source: &str) -> Signals {
    let group = table.groups.iter().find(|g| g.key == source);
    Signals {
        listed: health
            .into_iter()
            .flat_map(|h| &h.listed_on)
            .map(|l| (l.zone.clone(), l.since))
            .collect(),
        counts: group.map(|g| g.counts).unwrap_or_default(),
        deferrals_known: table.deferrals_since.is_some(),
        complaints_known: group.is_some_and(|g| g.complaints_known),
    }
}

impl WarmupJob {
    /// How many parts a day's number is divided into. A node in maintenance still sends
    /// what it has, so it counts.
    async fn parts(&self, snapshot: &Value) -> DomainResult<usize> {
        let shared = snapshot["global"]["cluster_throttles"] == true;
        match &self.nodes {
            Some(nodes) if !shared => Ok(nodes.list().await?.len()),
            _ => Ok(1),
        }
    }

    /// The schedule as it is after this check.
    async fn step(
        &self,
        schedule: WarmupSchedule,
        applied: Option<&WarmupSource>,
        health: &[IpHealth],
    ) -> DomainResult<WarmupSchedule> {
        let now = Utc::now();
        // Until a new name is applied, mail is counted under the old one.
        let source = applied.map(|a| &a.name).or(schedule.vmta_name.as_ref());
        let source = source.cloned().unwrap_or_default();
        let filter = StatsFilter {
            source: Some(source.clone()),
            ..StatsFilter::default()
        };
        let since = signals_from(Some(&schedule), now);
        let table = self
            .analytics
            .table(Dimension::Source, since, &filter)
            .await?;
        let health = health.iter().find(|h| Some(&h.ip) == schedule.ip.as_ref());
        let signals = signals(&table, health, &source);
        let in_force = applied.is_some_and(|a| Some(&a.ip) == schedule.ip.as_ref());
        let Some(step) = next_step(&schedule, &signals, in_force, now) else {
            return Ok(schedule);
        };
        if self.schedules.advance(&schedule, &step, None).await? {
            if let Some((kind, detail)) = &step.event {
                tracing::info!(source, kind, detail, "warm-up");
            }
            return Ok(step.next);
        }
        // Someone changed it just now; the next check sees what it is.
        Ok(schedule)
    }

    async fn check(
        &self,
        schedule: WarmupSchedule,
        applied: &BTreeMap<Uuid, WarmupSource>,
        health: &[IpHealth],
        parts: usize,
    ) -> DomainResult<()> {
        let (Some(vmta), Some(ip)) = (schedule.vmta_id, &schedule.ip) else {
            return Ok(());
        };
        let known = self
            .step(schedule.clone(), applied.get(&vmta), health)
            .await;
        // Without statistics, the number of the day is still needed.
        let now = known.as_ref().unwrap_or(&schedule);
        let daily = now.daily_limit().filter(|_| now.status.limits());
        let limit = daily.map(|n| node_limit(n, parts));
        self.limits.set(vmta, ip, limit.as_deref()).await?;
        known.map(|_| ())
    }
}

#[async_trait]
impl Job for WarmupJob {
    fn name(&self) -> String {
        "warmup".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        let version = self.applied.active_version().await?;
        let snapshot = version.map(|v| v.snapshot).unwrap_or_default();
        let mut applied: BTreeMap<Uuid, WarmupSource> = applied_warmups(&snapshot)
            .into_iter()
            .map(|w| (w.id, w))
            .collect();
        let schedules = self.schedules.list().await?;
        let running: Vec<_> = schedules
            .into_iter()
            .filter(|s| s.status.limits())
            .collect();
        if running.is_empty() && applied.is_empty() {
            return Ok(());
        }
        let parts = self.parts(&snapshot).await?;
        let health = self.health.list().await?;
        let mut result = Ok(());
        for schedule in running {
            let vmta = schedule.vmta_id;
            let checked = self.check(schedule, &applied, &health, parts).await;
            // A problem with one does not keep the others from going on.
            result = checked.and(result);
            if let Some(vmta) = vmta {
                applied.remove(&vmta);
            }
        }
        // The policy still asks for these, but they are done or deleted.
        for (vmta, w) in &applied {
            result = self.limits.set(*vmta, &w.ip, None).await.and(result);
        }
        result
    }
}
