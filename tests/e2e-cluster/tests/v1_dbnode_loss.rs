//! T018 [US1] — Scenario V1: mail keeps flowing when the Postgres node dies.
//!
//! SCAFFOLD. `tests/e2e-cluster/` is not yet a workspace member; the harness
//! runner crate is wired up in Phase 9 (task T049). This file captures the
//! scenario so it is ready to drop into that crate. Maps to SC-001 and SC-007.
//!
//! Steps (driven against `docker-compose.cluster.yml`, see ../PLAN.md):
//!   1. Bring up the 3-node cluster; log in; create a VMTA + routing rule;
//!      apply config on the leader so every node holds the applied policy.
//!   2. Start a steady stream of injections through haproxy (the `/inject`
//!      GreenArrow endpoint) using a credential created in step 1 — this warms
//!      the Valkey injection-auth cache on each node (US1 implementation).
//!   3. `docker kill` the node hosting Postgres.
//!   4. Assert, for the duration of the outage:
//!        - injections to the surviving nodes keep returning 202 Accepted
//!          (auth served from the Valkey cache, no synchronous Postgres read),
//!        - queued mail keeps being delivered by kumod (applied on-disk policy),
//!        - `GET /cluster/buffer` shows postgres_reachable=false and a growing
//!          pending_count (events buffered, not lost — validated fully by V2),
//!        - zero rejections attributable to Postgres being unreachable.
//!   5. Restart the Postgres node; assert mail flow was uninterrupted and no
//!      manual intervention was needed.

#[test]
#[ignore = "requires the 3-node e2e harness (docker-compose.cluster.yml); runner wired in T049"]
fn v1_db_node_loss_keeps_mail_flowing() {
    // Implemented against the harness runner crate (T049). The unit-level proof
    // that injection auth is Postgres-independent lives in
    // crates/iris-api/tests/injection_no_pg.rs (T019).
}
