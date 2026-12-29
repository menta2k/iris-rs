//! Plans how to go back to an earlier version (spec 011 US3): what changes, what is
//! switched off, and what is in the way. Changes nothing by itself.

use std::collections::BTreeSet;

use iris_core::entity::{Listener, RoutingRule, Vmta, VmtaGroup};
use iris_core::{
    is_masked, mask_credentials, ConfigCatalog, ConfigSnapshot, ConfigVersion, DomainResult,
    InboundRouteEntry, RestoreChange, Revision, VersionId, CURRENT_POLICY_FORMAT,
};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::diff::{diff, Change, Difference, Entity};
use crate::node_identity::has_node_scope;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryRef {
    pub entity: Entity,
    pub name: String,
}

/// Why a version cannot be restored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Obstacle {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestorePlan {
    pub from_version: VersionId,
    /// Identifies the saved configuration, with its disabled entries, that this plan is
    /// for. Not the revision that Apply takes.
    pub base_revision: Revision,
    pub changes: Vec<Difference>,
    /// Entries that did not exist in the version.
    pub disabled: Vec<EntryRef>,
    /// The same, for entries that cannot be disabled.
    pub removed: Vec<EntryRef>,
    pub obstacles: Vec<Obstacle>,
    pub not_restorable: Vec<Difference>,
}

/// The types of entries that `change` writes, for the permission check.
#[must_use]
pub fn touched(change: &RestoreChange) -> BTreeSet<Entity> {
    [
        (Entity::Listener, change.listeners.is_empty()),
        (Entity::Vmta, change.vmtas.is_empty()),
        (Entity::VmtaGroup, change.vmta_groups.is_empty()),
        (Entity::RoutingRule, change.routing_rules.is_empty()),
        (Entity::Dkim, change.dkim.is_empty()),
        (
            Entity::TlsPolicy,
            change.tls_policies.is_empty() && change.removed_tls_policies.is_empty(),
        ),
        (Entity::InboundRoute, change.inbound_routes.is_empty()),
    ]
    .into_iter()
    .filter(|(_, untouched)| !untouched)
    .map(|(entity, _)| entity)
    .collect()
}

/// An entry with an id, a unique name and a switch.
trait Named: Clone + PartialEq {
    const ENTITY: Entity;
    fn id(&self) -> Uuid;
    fn name(&self) -> String;
    fn enabled(&mut self) -> &mut bool;
    /// The node it needs, if it is in use.
    fn node(&self) -> Option<&String> {
        None
    }
}

macro_rules! named {
    ($type:ty, $entity:expr, $name:expr, $node:expr) => {
        impl Named for $type {
            const ENTITY: Entity = $entity;
            fn id(&self) -> Uuid {
                self.id
            }
            fn name(&self) -> String {
                $name(self)
            }
            fn enabled(&mut self) -> &mut bool {
                &mut self.enabled
            }
            fn node(&self) -> Option<&String> {
                let node: fn(&Self) -> Option<&String> = $node;
                node(self).filter(|_| self.enabled)
            }
        }
    };
}
named!(
    Listener,
    Entity::Listener,
    |l: &Listener| l.name.clone(),
    |l| l.node_id.as_ref()
);
named!(Vmta, Entity::Vmta, |v: &Vmta| v.name.clone(), |v| v
    .owner_node
    .as_ref());
named!(
    VmtaGroup,
    Entity::VmtaGroup,
    |g: &VmtaGroup| g.name.clone(),
    |_| None
);
named!(
    RoutingRule,
    Entity::RoutingRule,
    |r: &RoutingRule| if r.name.is_empty() {
        format!("priority {} to {}", r.priority, r.egress_pool)
    } else {
        r.name.clone()
    },
    |_| None
);

struct Planner<'a> {
    catalog: &'a ConfigCatalog,
    change: RestoreChange,
    disabled: Vec<EntryRef>,
    removed: Vec<EntryRef>,
    obstacles: Vec<Obstacle>,
}

impl Planner<'_> {
    fn obstacle(&mut self, code: &'static str, message: String) {
        self.obstacles.push(Obstacle { code, message });
    }

    fn switch_off(&mut self, entity: Entity, name: &str) {
        self.disabled.push(EntryRef {
            entity,
            name: name.to_string(),
        });
    }

    /// The entries to write, so that `saved` becomes `wanted`.
    fn named<T: Named>(&mut self, saved: &[T], wanted: &[T]) -> Vec<T> {
        let nodes = &self.catalog.nodes;
        let missing: Vec<_> = wanted
            .iter()
            .filter_map(|w| Some((w.name(), w.node()?)))
            .filter(|(_, node)| !nodes.is_empty() && !nodes.contains(node))
            .map(|(name, node)| format!("{name} belongs to node {node}, which is not registered"))
            .collect();
        for message in missing {
            self.obstacle("NODE_MISSING", message);
        }
        let mut write: Vec<T> = wanted
            .iter()
            .filter(|w| !saved.contains(w))
            .cloned()
            .collect();
        let extra = saved
            .iter()
            .filter(|s| !wanted.iter().any(|w| w.id() == s.id()));
        for entry in extra {
            // Routing rules are only described by their "name", which need not be unique.
            let taken =
                T::ENTITY != Entity::RoutingRule && wanted.iter().any(|w| w.name() == entry.name());
            if taken {
                let message = format!("the name {} is used by a newer entry", entry.name());
                self.obstacle("NAME_TAKEN", message);
            }
            let mut off = entry.clone();
            if std::mem::replace(off.enabled(), false) {
                self.switch_off(T::ENTITY, &entry.name());
                write.push(off);
            }
        }
        write
    }

    /// Keys are not restored: an older one may be replaced because it was stolen. The
    /// current key of the domain signs, and the plan lists the other selector.
    fn dkim(&mut self, version: &ConfigSnapshot) {
        for signer in &version.dkim_signers {
            let key = self.catalog.dkim.iter().find(|d| d.domain == signer.domain);
            match key {
                Some(d) if d.enabled => {}
                Some(d) => self.change.dkim.push((d.domain.clone(), true)),
                None => self.obstacle(
                    "DKIM_KEY_MISSING",
                    format!("{} has no signing key any more", signer.domain),
                ),
            }
        }
        let catalog = self.catalog;
        for d in catalog.dkim.iter().filter(|d| d.enabled) {
            if !version.dkim_signers.iter().any(|s| s.domain == d.domain) {
                self.change.dkim.push((d.domain.clone(), false));
                self.switch_off(Entity::Dkim, &d.domain);
            }
        }
    }

    fn tls(&mut self, version: &ConfigSnapshot) {
        let saved = &self.catalog.tls_policies;
        let wanted = &version.tls_policies;
        self.change.tls_policies = wanted
            .iter()
            .filter(|p| !saved.contains(p))
            .cloned()
            .collect();
        for p in saved {
            if !wanted.iter().any(|w| w.domain == p.domain) {
                self.change.removed_tls_policies.push(p.domain.clone());
                self.removed.push(EntryRef {
                    entity: Entity::TlsPolicy,
                    name: p.domain.clone(),
                });
            }
        }
    }

    fn inbound(&mut self, version: &ConfigSnapshot) {
        let catalog = self.catalog;
        for route in &version.inbound_routes {
            let saved = catalog
                .inbound_routes
                .iter()
                .find(|s| s.route.domain == route.domain);
            if route.kind == "webhook" && route.webhook_sign && !saved.is_some_and(|s| s.has_secret)
            {
                let message = format!("the signing secret of {} no longer exists", route.domain);
                self.obstacle("WEBHOOK_SECRET_MISSING", message);
            }
            // The history has no passwords, so the current one is used.
            let current = saved.map(|s| &s.route.destination);
            let same = current.filter(|c| mask_credentials(c) == route.destination);
            if same.is_none() && is_masked(&route.destination) {
                let message = format!(
                    "the address for {} had a password, which is not kept in the history",
                    route.domain
                );
                self.obstacle("WEBHOOK_ADDRESS_INCOMPLETE", message);
            }
            let route = InboundRouteEntry {
                destination: same.unwrap_or(&route.destination).clone(),
                ..route.clone()
            };
            if !saved.is_some_and(|s| s.enabled && s.route == route) {
                self.change.inbound_routes.push((route, true));
            }
        }
        for s in catalog.inbound_routes.iter().filter(|s| s.enabled) {
            let domain = &s.route.domain;
            if !version.inbound_routes.iter().any(|r| r.domain == *domain) {
                self.change.inbound_routes.push((s.route.clone(), false));
                self.switch_off(Entity::InboundRoute, domain);
            }
        }
    }

    fn users(&mut self, version: &ConfigSnapshot) {
        for user in &version.smtp_auth_users {
            if !self.catalog.credentials.iter().any(|c| c.username == *user) {
                self.obstacle(
                    "SMTP_USER_MISSING",
                    format!("the SMTP user {user} no longer exists"),
                );
            }
        }
    }

    /// Users are not restored: switching a password back on must be a decision of its
    /// own. Lists those that will really differ.
    fn user_differs(&self, d: &Difference, version: &ConfigSnapshot) -> bool {
        let active = self
            .catalog
            .credentials
            .iter()
            .any(|c| c.username == d.name && c.enabled);
        match d.change {
            // It comes back by itself, with the listener that asks for passwords.
            Change::Added => !active,
            _ => version.listeners.iter().any(|l| l.require_auth),
        }
    }
}

/// Obstacles of the stored form itself. The rest of a plan makes no sense with them.
fn unreadable(version: &ConfigVersion) -> Option<Obstacle> {
    let newer = i64::from(version.policy_format) > i64::from(CURRENT_POLICY_FORMAT);
    if newer || serde_json::from_value::<ConfigSnapshot>(version.snapshot.clone()).is_err() {
        return Some(Obstacle {
            code: "FORMAT_NOT_SUPPORTED",
            message: "it was saved by a release of Iris with another format".into(),
        });
    }
    (!has_node_scope(&version.snapshot)).then(|| Obstacle {
        code: "NO_NODE_ASSIGNMENT",
        message: "it was saved by Iris 0.3 or earlier, without the nodes of its entries".into(),
    })
}

/// The version with the present names of routing rules, where it is from before they had any.
fn with_rule_names(version: &Value, current: &ConfigSnapshot) -> Value {
    let mut version = version.clone();
    let rules = version
        .get_mut("routing_rules")
        .and_then(Value::as_array_mut);
    for rule in rules.into_iter().flatten() {
        let id = rule["id"].as_str().unwrap_or_default();
        let known = current
            .routing_rules
            .iter()
            .find(|r| r.id.to_string() == id);
        if let (Some(known), Some(fields)) = (known, rule.as_object_mut()) {
            if !known.name.is_empty() && !fields.contains_key("name") {
                fields.insert("name".into(), known.name.clone().into());
            }
        }
    }
    version
}

/// Plans to go back to `version`. `current` is the snapshot of `catalog`, and
/// `stored_current` the form of it that versions have.
///
/// # Errors
/// If the version cannot be read although its format is supported (a bug).
pub fn plan_restore(
    version: &ConfigVersion,
    catalog: &ConfigCatalog,
    (current, stored_current): (&ConfigSnapshot, &Value),
    base_revision: Revision,
) -> DomainResult<(RestorePlan, RestoreChange)> {
    let mut planner = Planner {
        catalog,
        change: RestoreChange::default(),
        disabled: vec![],
        removed: vec![],
        obstacles: vec![],
    };
    let mut differences = vec![];
    if let Some(obstacle) = unreadable(version) {
        planner.obstacles.push(obstacle);
    } else {
        let saved = with_rule_names(&version.snapshot, current);
        let wanted: ConfigSnapshot = serde_json::from_value(saved.clone())
            .map_err(|e| iris_core::DomainError::internal(format!("read version: {e}")))?;
        let wanted = wanted.sorted();
        planner.change.listeners = planner.named(&current.listeners, &wanted.listeners);
        planner.change.vmtas = planner.named(&current.vmtas, &wanted.vmtas);
        planner.change.vmta_groups = planner.named(&current.vmta_groups, &wanted.vmta_groups);
        planner.change.routing_rules = planner.named(&current.routing_rules, &wanted.routing_rules);
        planner.dkim(&wanted);
        planner.tls(&wanted);
        planner.inbound(&wanted);
        planner.users(&wanted);
        differences = diff(stored_current, &saved);
        differences.retain(|d| match d.entity {
            Entity::SmtpAuthUser => planner.user_differs(d, &wanted),
            Entity::Global => true,
            // Listed as disabled or removed instead.
            _ => d.change != Change::Removed,
        });
    }
    let (changes, not_restorable) = differences.into_iter().partition(|d| d.restorable);
    let plan = RestorePlan {
        from_version: version.info.version,
        base_revision,
        changes,
        disabled: planner.disabled,
        removed: planner.removed,
        obstacles: planner.obstacles,
        not_restorable,
    };
    Ok((plan, planner.change))
}
