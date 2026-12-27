# Tasks: Node maintenance and rolling deployment

**Input**: [spec](./spec.md), [plan](./plan.md), [data model](./data-model.md), [API](./contracts/maintenance-api.md)

## Phase 1: Foundation

- [X] T001 Migration (data-model.md `deployments.state`, `deployments.soak_secs`, `deployments.reason`, `deployment_nodes.position`, `deployment_nodes.state`, `deployment_nodes.error`, `cluster_nodes.maintenance_reason`) in `crates/iris-db/migrations/0030_node_maintenance.sql`

## Phase 2: User Story 1 - Maintenance (P1)

- [X] T002 [P] [US1] Render tests: unchanged without, handler outside init with maintenance, in `crates/iris-policy/tests/node_render.rs`
- [X] T003 [P] [US1] Reconciler tests: maintenance renders again without a new publication in `crates/iris-workers/tests/config_reconcile.rs`
- [X] T004 [US1] Identity, template, reconciler, registry
- [X] T005 [US1] Contract tests, endpoints, `/health/traffic` in `crates/iris-api/src/handlers/maintenance.rs`
- [X] T006 [US1] Cluster page with tests in `frontend/src/pages/operations/ClusterHealth.vue`

## Phase 3: User Story 2 - Node by node (P1)

- [X] T007 [P] [US2] Tests of the pure decision, every transition, in `crates/iris-cluster/src/deployment.rs`
- [X] T008 [P] [US2] Repository and reconciler tests: gate, failure, leader change
- [X] T009 [US2] Repository, gate in the reconciler, leader job in `crates/iris-workers/src/deployment.rs`
- [X] T010 [US2] Apply option, deployment endpoints, contract tests
- [X] T011 [US2] Apply dialog and `frontend/src/components/DeploymentPanel.vue` with tests

## Phase 4: Polish

- [X] T012 [P] Docs: `docs/deploy-bare-metal-cluster.md`, release notes
- [X] T013 Live check on three nodes; full suite; review; record results

## Results

- The reconciler, leader job and endpoints are tested together on three nodes with a real database in `crates/iris-api/tests/contract/maintenance.rs`; this replaces separate tests with fakes (T003, T008).
- Full suite: 123 test binaries, 757 tests, none skipped; 107 frontend tests.
- Live, three nodes with KumoMTA 2026.12.14: new mail is refused 3 to 6 seconds after maintenance starts and accepted 3 seconds after it ends, without a restart of KumoMTA. After switching on, off and on within 10 seconds it took 35 seconds, because KumoMTA compares its policy only every 10 seconds; a node therefore counts as empty after 60 seconds at the earliest. 12 of 12 waiting messages were delivered during maintenance.
- A deployment on three healthy nodes took 129 seconds with the default waiting time. With KumoMTA stopped on the first node, it stopped and no other node got the configuration. It went on after the leader was switched off.
- KumoMTA must watch its policy (below `/opt/kumomta/etc`, no reload command), as the installation guide says. With a reload command that sends SIGHUP, KumoMTA stops and maintenance causes a restart.

## Review

An independent review found 5 serious and 5 medium problems. All are fixed, with tests:

- After a finished deployment, all KumoMTA could restart at once, for example after an update of Iris. Only a node whose turn it is skips the limit now.
- A node that was left out took the configuration anyway. It is `excluded` now and keeps what it has.
- A node counted as empty although it had not begun to refuse mail. It must say so first (`accepting` until then).
- A node that waits needed the present secrets to render again, so a deleted key kept it from refusing mail.
- `/health/traffic` hung with the database. It answers within 1.5 seconds with the last known state.
- After a failed install the new policy stayed on disk; the earlier one is written back.
- A node that restarted while it was checked counted as failed or as healthy too early.
- An install that could not be recorded is repeated.
- Nodes without the active configuration are named on KumoMTA Config, and the preview compares with what they use.
- A pause of the database stopped a healthy deployment. Silence counts only after 40 seconds of looking.
- Smaller: node by node needs `cluster:write`, order and deployment are in the audit log, errors of actions stay visible, the queue report works without `message_count`.

Measured: KumoMTA 2026.12.14 answers `/api/check-liveness/v1` with 500 when it cannot load its policy, and for up to 70 seconds after it got a good one. The first answer may therefore take 120 seconds. Live on three nodes: a policy that does not load stopped the deployment after 12 seconds and reached no other node.
