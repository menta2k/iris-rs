# Implementation Plan: Node maintenance and rolling deployment

**Branch**: `017-node-maintenance` | **Date**: 2026-12-27 | **Spec**: [spec.md](./spec.md)

## Summary

Maintenance is a column of the node registry; the node's own render adds one handler while it is set. A deployment is a row that says which nodes may take the published configuration; each node checks it before adopting, and a job on the leader moves it forward.

## Technical Context

**Language**: Rust (stable), TypeScript with Vue 3 | **Storage**: PostgreSQL
**Testing**: cargo test with real PG and stub MTA; live check on three nodes | **Scale**: up to 20 nodes

## Constitution Check

II states as enums, III tests first, IV cluster routes extended, V maintenance is node identity, not in the shared snapshot, VI pure decisions in `iris-cluster`, VII audited, VIII `cluster:write`. No violations.

## Structure

```text
crates/iris-db/migrations/0030_node_maintenance.sql
crates/iris-cluster/src/deployment.rs           pure decision: wait, next, stop, done
crates/iris-core/src/{deployment,snapshot}.rs   types; NodeIdentity.maintenance
crates/iris-policy/src/{render,templates}       refusal handler
crates/iris-workers/src/{config_reconcile,deployment}.rs
crates/iris-db/src/repo/deployment.rs
crates/iris-api/src/handlers/maintenance.rs
frontend/src/pages/operations/{ClusterHealth,KumoConfig}.vue, components/DeploymentPanel.vue
```
