//! Compares configurations entry by entry (spec 011 FR-006). Works on stored JSON, so
//! that versions from older and newer releases can be compared too. Credentials in
//! URLs are masked in the result (FR-010).

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use iris_core::mask_strings;
use serde::Serialize;
use serde_json::{json, Map, Value};
use similar::TextDiff;

/// Longer comparisons are finished less precisely.
const TEXT_DIFF_TIME: Duration = Duration::from_secs(1);

/// The types of entries, in the order in which differences are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Entity {
    Listener,
    Vmta,
    VmtaGroup,
    RoutingRule,
    Dkim,
    TlsPolicy,
    InboundRoute,
    SmtpAuthUser,
    Warmup,
    Global,
}

/// The entity, and where its entries are in a snapshot.
const LISTS: [(Entity, &str); 9] = [
    (Entity::Listener, "listeners"),
    (Entity::Vmta, "vmtas"),
    (Entity::VmtaGroup, "vmta_groups"),
    (Entity::RoutingRule, "routing_rules"),
    (Entity::Dkim, "dkim_signers"),
    (Entity::TlsPolicy, "tls_policies"),
    (Entity::InboundRoute, "inbound_routes"),
    (Entity::SmtpAuthUser, "smtp_auth_users"),
    (Entity::Warmup, "warmups"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldChange {
    pub field: String,
    pub old: Value,
    pub new: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Difference {
    pub entity: Entity,
    pub name: String,
    pub change: Change,
    pub fields: Vec<FieldChange>,
    /// False for what comes from a node's configuration file, for SMTP users
    /// and for warm-up.
    pub restorable: bool,
}

struct Entry {
    id: Option<String>,
    name: String,
    fields: Map<String, Value>,
}

fn text<'a>(fields: &'a Map<String, Value>, key: &str) -> &'a str {
    fields.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Routing rules of earlier versions have no name.
fn rule_name(fields: &Map<String, Value>) -> String {
    if !text(fields, "name").is_empty() {
        return text(fields, "name").to_string();
    }
    let priority = fields.get("priority").and_then(Value::as_i64);
    let target = [text(fields, "egress_pool"), text(fields, "mailclass")]
        .into_iter()
        .find(|t| !t.is_empty())
        .unwrap_or("no pool");
    format!("priority {} to {target}", priority.unwrap_or_default())
}

fn member(m: &Value) -> Value {
    let name = m["vmta_name"].as_str().unwrap_or("?");
    json!(format!("{name} (weight {})", m["weight"]))
}

fn entry(entity: Entity, value: &Value) -> Entry {
    let mut fields = match value {
        Value::Object(fields) => fields.clone(),
        other => Map::from_iter([("name".to_string(), other.clone())]),
    };
    let id = fields
        .remove("id")
        .and_then(|id| id.as_str().map(String::from));
    if let Some(Value::Array(members)) = fields.get_mut("members") {
        members.iter_mut().for_each(|m| *m = member(m));
    }
    let name = match entity {
        Entity::RoutingRule => rule_name(&fields),
        Entity::Dkim | Entity::TlsPolicy | Entity::InboundRoute => {
            text(&fields, "domain").to_string()
        }
        _ => text(&fields, "name").to_string(),
    };
    Entry { id, name, fields }
}

fn entries(snapshot: &Value, entity: Entity, list: &str) -> Vec<Entry> {
    let items = snapshot.get(list).and_then(Value::as_array);
    items
        .into_iter()
        .flatten()
        .map(|v| entry(entity, v))
        .collect()
}

/// A field that an older release did not know has the value that means "not used".
fn is_unset(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.values().all(is_unset),
    }
}

fn field_changes(old: &Map<String, Value>, new: &Map<String, Value>) -> Vec<FieldChange> {
    let keys: std::collections::BTreeSet<_> = old.keys().chain(new.keys()).collect();
    keys.into_iter()
        .filter(|k| match (old.get(*k), new.get(*k)) {
            (Some(a), Some(b)) => a != b,
            (Some(only), None) | (None, Some(only)) => !is_unset(only),
            (None, None) => false,
        })
        .map(|k| {
            let value = |of: &Map<String, Value>| of.get(k).cloned().unwrap_or_default();
            FieldChange {
                field: k.clone(),
                old: value(old),
                new: value(new),
            }
        })
        .collect()
}

fn restorable(entity: Entity, change: Change) -> bool {
    match entity {
        Entity::Global | Entity::SmtpAuthUser | Entity::Warmup => false,
        // Another selector is another key, and a restore keeps the current one.
        Entity::Dkim => change != Change::Changed,
        _ => true,
    }
}

fn difference(entity: Entity, old: Option<&Entry>, new: Option<&Entry>) -> Option<Difference> {
    let none = Map::new();
    let fields = field_changes(
        old.map_or(&none, |e| &e.fields),
        new.map_or(&none, |e| &e.fields),
    );
    let change = match (old, new) {
        (None, _) => Change::Added,
        (_, None) => Change::Removed,
        _ if fields.is_empty() => return None,
        _ => Change::Changed,
    };
    Some(Difference {
        entity,
        name: new.or(old).map(|e| e.name.clone()).unwrap_or_default(),
        change,
        restorable: restorable(entity, change),
        fields,
    })
}

/// Matches by id, and what is left by name.
fn compare(entity: Entity, old: &[Entry], new: &[Entry]) -> Vec<Difference> {
    let mut partner: BTreeMap<usize, usize> = BTreeMap::new();
    let mut taken = vec![false; old.len()];
    let by_id = |e: &Entry| e.id.as_ref().map(ToString::to_string);
    let by_name = |e: &Entry| Some(e.name.clone());
    for key in [&by_id as &dyn Fn(&Entry) -> Option<String>, &by_name] {
        let mut free: BTreeMap<String, VecDeque<usize>> = BTreeMap::new();
        for (o, a) in old.iter().enumerate().filter(|(o, _)| !taken[*o]) {
            if let Some(key) = key(a) {
                free.entry(key).or_default().push_back(o);
            }
        }
        for (n, b) in new.iter().enumerate() {
            if partner.contains_key(&n) {
                continue;
            }
            let found = key(b).and_then(|k| free.get_mut(&k)?.pop_front());
            if let Some(o) = found {
                taken[o] = true;
                partner.insert(n, o);
            }
        }
    }
    let gone = (0..old.len())
        .filter(|o| !taken[*o])
        .map(|o| (Some(&old[o]), None));
    let there = new
        .iter()
        .enumerate()
        .map(|(n, b)| (partner.get(&n).map(|o| &old[*o]), Some(b)));
    gone.chain(there)
        .filter_map(|(a, b)| difference(entity, a, b))
        .collect()
}

/// `{"verp": {"enabled": true}}` as `{"verp.enabled": true}`.
fn flatten(prefix: &str, value: &Value, out: &mut Map<String, Value>) {
    match value {
        Value::Object(fields) => {
            for (k, v) in fields {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(&path, v, out);
            }
        }
        other => {
            out.insert(prefix.to_string(), other.clone());
        }
    }
}

fn global(snapshot: &Value) -> Entry {
    let mut fields = Map::new();
    if let Some(value) = snapshot.get("global") {
        flatten("", value, &mut fields);
    }
    Entry {
        id: None,
        name: "Settings".into(),
        fields,
    }
}

/// What changes from `old` to `new`, sorted by type and name.
#[must_use]
pub fn diff(old: &Value, new: &Value) -> Vec<Difference> {
    let masked = |snapshot: &Value| {
        let mut snapshot = snapshot.clone();
        mask_strings(&mut snapshot);
        snapshot
    };
    let (old, new) = (&masked(old), &masked(new));
    let mut all: Vec<Difference> = LISTS
        .iter()
        .flat_map(|(entity, list)| {
            let (a, b) = (entries(old, *entity, list), entries(new, *entity, list));
            compare(*entity, &a, &b)
        })
        .collect();
    all.extend(difference(
        Entity::Global,
        Some(&global(old)),
        Some(&global(new)),
    ));
    all.sort_by(|a, b| (a.entity, &a.name, a.change).cmp(&(b.entity, &b.name, b.change)));
    all
}

/// `{"vmta": {"added": 1, "changed": 2}}`
#[must_use]
pub fn summary(changes: &[Difference]) -> Value {
    let mut counts: BTreeMap<Entity, BTreeMap<Change, usize>> = BTreeMap::new();
    for c in changes {
        *counts
            .entry(c.entity)
            .or_default()
            .entry(c.change)
            .or_default() += 1;
    }
    serde_json::to_value(counts).unwrap_or_default()
}

/// The generated policies as a unified diff. Empty if they are the same.
#[must_use]
pub fn policy_diff((old_name, old): (&str, &str), (new_name, new): (&str, &str)) -> String {
    TextDiff::configure()
        .timeout(TEXT_DIFF_TIME)
        .diff_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(old_name, new_name)
        .to_string()
}
