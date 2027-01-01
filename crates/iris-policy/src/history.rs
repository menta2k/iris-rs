//! Comparing and restoring versions of the configuration (spec 011 US2, US3).

use std::collections::BTreeSet;
use std::sync::Mutex;

use iris_core::{
    revision_changed, stored_snapshot, AppliedConfig, ClusterNode, ConfigCatalog, ConfigVersion,
    ConfigVersionInfo, DomainError, DomainResult, ErrorKind, Page, Pagination, RestoreChange,
    RestoreDecision, Revision, VersionId,
};
use serde::Serialize;
use serde_json::{json, Value};

use crate::apply::{Pending, PolicyService};
use crate::checksum::sha256_hex;
use crate::diff::{diff, policy_diff, Difference, Entity};
use crate::node_identity::{decode_snapshot, has_node_scope, node_identity, peer_proxies};
use crate::render::render_for_node;
use crate::restore_plan::{plan_restore, touched, RestorePlan};

/// One side of a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Version(VersionId),
    /// What is saved, but not necessarily applied.
    Pending,
}

/// A configuration whose policy can be simulated (spec 019).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Active,
    Pending,
    Version(VersionId),
}

#[derive(Debug, Clone)]
pub struct SimulatedPolicy {
    pub revision: Revision,
    /// Without credentials.
    pub content: String,
    /// Sanitized snapshot used to attribute simulated decisions.
    pub snapshot: Value,
    pub version: Option<VersionId>,
    pub node_id: Option<String>,
}

struct Loaded {
    name: String,
    revision: Revision,
    snapshot: Value,
    content: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Comparison {
    pub changes: Vec<Difference>,
    pub policy_diff: String,
    /// What the reader has to know about the comparison itself.
    pub notes: Vec<String>,
}

fn notes(sides: [&Loaded; 2], changes: &[Difference], policy_diff: &str) -> Vec<String> {
    let mut notes: Vec<String> = sides
        .iter()
        .filter(|s| !has_node_scope(&s.snapshot))
        .map(|s| {
            let name = &s.name;
            format!(
                "{name} was saved by Iris 0.3 or earlier, which did not record node assignments."
            )
        })
        .collect();
    let same = sides[0].revision == sides[1].revision;
    if !same && changes.is_empty() && policy_diff.is_empty() {
        notes.push("Only passwords in addresses differ. They are not kept in the history.".into());
    } else if !same && changes.is_empty() {
        notes.push("No entry differs, only the policy that Iris generates.".into());
    } else if same && !changes.is_empty() {
        notes.push("Only disabled entries differ, so there is nothing to apply.".into());
    }
    notes
}

/// Identifies the saved configuration with everything that a restore can overwrite.
fn base_revision(pending: &Pending) -> DomainResult<Revision> {
    let catalog = serde_json::to_string(&pending.catalog)
        .map_err(|e| DomainError::internal(format!("serialize configuration: {e}")))?;
    let text = format!("{}\n{catalog}", pending.revision.0);
    Ok(Revision(sha256_hex(&text)))
}

/// Decides on a restore while the configuration is locked.
struct Decision<'a> {
    service: &'a PolicyService,
    version: &'a ConfigVersion,
    base_revision: &'a str,
    permit: &'a (dyn Fn(&BTreeSet<Entity>) -> DomainResult<()> + Send + Sync),
    plan: Mutex<Option<RestorePlan>>,
}

impl RestoreDecision for Decision<'_> {
    fn decide(&self, catalog: &ConfigCatalog) -> DomainResult<RestoreChange> {
        let (plan, change) = self.service.plan(self.version, catalog.clone())?;
        (self.permit)(&touched(&change))?;
        if plan.base_revision.0 != self.base_revision {
            return Err(revision_changed(&plan.base_revision.0));
        }
        if !plan.obstacles.is_empty() {
            return Err(DomainError::new(
                ErrorKind::Conflict,
                "RESTORE_BLOCKED",
                format!("{} cannot be restored", self.version.info.version),
            )
            .with_details(json!({ "obstacles": plan.obstacles })));
        }
        if let Ok(mut slot) = self.plan.lock() {
            *slot = Some(plan);
        }
        Ok(change)
    }

    fn revision(&self, restored: &ConfigCatalog) -> DomainResult<Revision> {
        Ok(self.service.pending_of(restored.clone())?.revision)
    }
}

/// The policy for a snapshot without credentials.
pub(crate) fn stored_policy(stored: &serde_json::Value) -> DomainResult<String> {
    let snapshot: iris_core::ConfigSnapshot = serde_json::from_value(stored.clone())
        .map_err(|e| DomainError::internal(format!("read snapshot: {e}")))?;
    Ok(crate::render(&snapshot)?.content)
}

/// The policy of the node `me` for a snapshot without credentials.
fn policy_for(
    me: &ClusterNode,
    nodes: &[ClusterNode],
    stored: &serde_json::Value,
) -> DomainResult<String> {
    let snapshot = decode_snapshot(&stored.to_string(), me, nodes)?;
    let proxies = peer_proxies(nodes, &me.node_id);
    let identity = node_identity(me, &snapshot, &proxies);
    Ok(render_for_node(&snapshot, &identity)?.content)
}

impl PolicyService {
    pub async fn versions(&self, page: Pagination) -> DomainResult<Page<ConfigVersionInfo>> {
        self.state.versions(page).await
    }

    pub async fn version(&self, id: VersionId) -> DomainResult<ConfigVersion> {
        self.state.version(id).await
    }

    async fn load(&self, side: Side) -> DomainResult<Loaded> {
        Ok(match side {
            Side::Version(id) => {
                let v = self.state.version(id).await?;
                Loaded {
                    name: id.to_string(),
                    revision: v.revision,
                    snapshot: v.snapshot,
                    content: v.content,
                }
            }
            Side::Pending => {
                let p = self.pending().await?;
                let stored = stored_snapshot(&p.snapshot)?;
                Loaded {
                    name: "not applied".into(),
                    revision: p.revision,
                    snapshot: stored.clone(),
                    content: stored_policy(&stored)?,
                }
            }
        })
    }

    /// The policy of `target`, in a cluster as the node `me` gets it. `None` if nothing
    /// was applied yet. `own` is what `me` uses if that is not the active configuration.
    pub async fn policy_of(
        &self,
        target: Target,
        me: Option<&ClusterNode>,
        nodes: &[ClusterNode],
        own: Option<&AppliedConfig>,
    ) -> DomainResult<Option<SimulatedPolicy>> {
        if let (Target::Active, Some(me), Some(own)) = (target, me, own) {
            // Read once to leave out the credentials, which it still has.
            let stored = stored_snapshot(&decode_snapshot(&own.snapshot, me, nodes)?)?;
            return Ok(Some(SimulatedPolicy {
                revision: Revision(own.checksum.clone()),
                content: policy_for(me, nodes, &stored)?,
                snapshot: stored,
                version: None,
                node_id: Some(me.node_id.clone()),
            }));
        }
        let side = match target {
            Target::Pending => Side::Pending,
            Target::Version(id) => Side::Version(id),
            Target::Active => match self.state.active_version().await? {
                Some(active) => Side::Version(active.info.version),
                None => return Ok(None),
            },
        };
        let version = match side {
            Side::Version(id) => Some(id),
            Side::Pending => None,
        };
        let loaded = self.load(side).await?;
        let content = match me {
            None => loaded.content,
            Some(me) => policy_for(me, nodes, &loaded.snapshot)?,
        };
        Ok(Some(SimulatedPolicy {
            revision: loaded.revision,
            content,
            snapshot: loaded.snapshot,
            version,
            node_id: me.map(|node| node.node_id.clone()),
        }))
    }

    pub async fn compare(&self, from: Side, to: Side) -> DomainResult<Comparison> {
        let (a, b) = (self.load(from).await?, self.load(to).await?);
        let changes = diff(&a.snapshot, &b.snapshot);
        let policy_diff = policy_diff((&a.name, &a.content), (&b.name, &b.content));
        let notes = notes([&a, &b], &changes, &policy_diff);
        Ok(Comparison {
            changes,
            policy_diff,
            notes,
        })
    }

    fn plan(
        &self,
        version: &ConfigVersion,
        catalog: ConfigCatalog,
    ) -> DomainResult<(RestorePlan, RestoreChange)> {
        let pending = self.pending_of(catalog)?;
        let base = base_revision(&pending)?;
        let stored = stored_snapshot(&pending.snapshot)?;
        plan_restore(
            version,
            &pending.catalog,
            (&pending.snapshot, &stored),
            base,
        )
    }

    /// What restoring `id` would change. Changes nothing.
    pub async fn restore_plan(&self, id: VersionId) -> DomainResult<RestorePlan> {
        let version = self.state.version(id).await?;
        Ok(self.plan(&version, self.catalog.read().await?)?.0)
    }

    /// Makes the saved configuration that of version `id`, completely or not at all.
    /// Nothing is applied. `permit` is asked with the types of entries that change.
    ///
    /// # Errors
    /// `REVISION_CHANGED` if the plan was made for another configuration than
    /// `base_revision`, `RESTORE_BLOCKED` if there are obstacles.
    pub async fn restore(
        &self,
        id: VersionId,
        base_revision: &str,
        actor: &str,
        permit: &(dyn Fn(&BTreeSet<Entity>) -> DomainResult<()> + Send + Sync),
    ) -> DomainResult<(Revision, RestorePlan)> {
        let result = self.try_restore(id, base_revision, actor, permit).await;
        let detail = match &result {
            Ok((revision, plan)) => json!({
                "revision": revision,
                "changes": plan.changes.len(),
                "disabled": plan.disabled,
                "removed": plan.removed,
            }),
            Err(e) => json!({ "problem": e.code, "message": e.message, "details": e.details }),
        };
        let target = Some(id.to_string());
        self.audit(actor, "kumo_config.restore", target, result.is_ok(), detail)
            .await;
        result
    }

    async fn try_restore(
        &self,
        id: VersionId,
        base_revision: &str,
        actor: &str,
        permit: &(dyn Fn(&BTreeSet<Entity>) -> DomainResult<()> + Send + Sync),
    ) -> DomainResult<(Revision, RestorePlan)> {
        let version = self.state.version(id).await?;
        let _lock = self.state.lock().await?;
        let decision = Decision {
            service: self,
            version: &version,
            base_revision,
            permit,
            plan: Mutex::new(None),
        };
        let result = self.catalog.restore(id, actor, &decision).await;
        let plan = decision.plan.into_inner().ok().flatten();
        let plan = plan.ok_or_else(|| DomainError::internal("restored without a plan"));
        Ok((result?, plan?))
    }
}
