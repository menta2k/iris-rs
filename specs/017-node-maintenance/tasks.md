# Tasks: Node maintenance and rolling deployment

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/maintenance-api.md)

## Phase 1: Foundation

- [ ] T001 Migration (data-model.md `deployments.state`, `deployments.soak_secs`, `deployments.reason`, `deployment_nodes.position`, `deployment_nodes.state`, `deployment_nodes.error`, `cluster_nodes.maintenance_reason`) in `crates/iris-db/migrations/0030_node_maintenance.sql`

## Phase 2: User Story 1 - Maintenance (P1)

- [ ] T002 [P] [US1] Render tests: unchanged without, handler outside init with maintenance, in `crates/iris-policy/tests/node_render.rs`
- [ ] T003 [P] [US1] Reconciler tests: maintenance renders again without a new publication in `crates/iris-workers/tests/config_reconcile.rs`
- [ ] T004 [US1] Identity, template, reconciler, registry
- [ ] T005 [US1] Contract tests, endpoints, `/health/traffic` in `crates/iris-api/src/handlers/maintenance.rs`
- [ ] T006 [US1] Cluster page with tests in `frontend/src/pages/operations/ClusterHealth.vue`

## Phase 3: User Story 2 - Node by node (P1)

- [ ] T007 [P] [US2] Tests of the pure decision, every transition, in `crates/iris-cluster/src/deployment.rs`
- [ ] T008 [P] [US2] Repository and reconciler tests: gate, failure, leader change
- [ ] T009 [US2] Repository, gate in the reconciler, leader job in `crates/iris-workers/src/deployment.rs`
- [ ] T010 [US2] Apply option, deployment endpoints, contract tests
- [ ] T011 [US2] Apply dialog and `frontend/src/components/DeploymentPanel.vue` with tests

## Phase 4: Polish

- [ ] T012 [P] Docs: `docs/deploy-bare-metal-cluster.md`, release notes
- [ ] T013 Live check on three nodes; full suite; review; record results
