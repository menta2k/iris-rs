//! `iris-policy` — deterministic, lint-gated KumoMTA policy generation and the
//! apply pipeline (constitution Principle V). Renders a sorted `ConfigSnapshot`
//! into Lua via minijinja, validates it with full_moon, computes full + init
//! checksums (reload vs restart), and applies through the `MtaAdapter`.

pub mod apply;
pub mod checksum;
pub mod lint;
pub mod render;
pub mod snapshot;

pub use apply::{PolicyService, PolicyStatus, PublishOutcome};
pub use checksum::{checksums, init_block, publish_checksum, sha256_hex};
pub use lint::lint;
pub use render::{render, render_for_node};
pub use snapshot::assemble;
