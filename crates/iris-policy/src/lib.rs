//! `iris-policy` — deterministic, lint-gated KumoMTA policy generation and the
//! apply pipeline (constitution Principle V). Renders a sorted `ConfigSnapshot`
//! into Lua via minijinja, validates it with full_moon, computes full + init
//! checksums (reload vs restart), and applies through the `MtaAdapter`.

pub mod apply;
pub mod checksum;
mod default_route;
pub mod diff;
pub mod history;
pub mod lint;
pub mod node_identity;
pub mod proxy_routes;
pub mod render;
pub mod restore_plan;
mod return_address;
pub mod snapshot;

pub use apply::{ApplyRequest, Pending, PolicyService, PolicyStatus, Preview, PublishOutcome};
pub use checksum::{checksums, init_block, publish_checksum, sha256_hex};
pub use diff::{diff, policy_diff, summary, Change, Difference, Entity, FieldChange};
pub use history::{Comparison, Side, SimulatedPolicy, Target};
pub use lint::lint;
pub use node_identity::{
    decode_snapshot, has_node_scope, node_effects, node_identity, peer_proxies, NodeEffect,
};
pub use render::{render, render_for_node};
pub use restore_plan::{plan_restore, touched, EntryRef, Obstacle, RestorePlan};
pub use snapshot::assemble;
