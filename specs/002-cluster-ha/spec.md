# Feature Specification: Cluster High Availability

**Feature Branch**: `002-cluster-ha`

**Created**: 2026-12-21

**Status**: Draft

**Input**: User description: "iris-rs cluster high-availability mode — N-node cluster (default 3), each node runs iris + kumomta + Valkey, Postgres on one node; mail must keep flowing and events must not be lost when the Postgres node dies; single-writer control plane elected by a Postgres-independent consensus mechanism; single-node deployment stays the default."

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Mail keeps flowing when the database node fails (Priority: P1)

An operator runs iris-rs across three nodes. The node that happens to host the database suffers a hardware fault or an OS reboot. Mail already queued and newly injected mail continues to be accepted and delivered by the two surviving nodes throughout the outage and after the node returns.

**Why this priority**: Mail delivery is the product's core job. If losing one node — even the database node — stops mail, the cluster has failed its only non-negotiable promise. This is the whole point of the feature.

**Independent Test**: Bring up a 3-node cluster, start a steady stream of injected mail, hard-stop the database-hosting node, and confirm injection and delivery continue on the surviving nodes with no rejected messages for the duration of the outage.

**Acceptance Scenarios**:

1. **Given** a healthy 3-node cluster accepting and delivering mail, **When** the database-hosting node is powered off, **Then** the surviving nodes keep accepting injected mail and keep delivering queued mail with no delivery-stopping errors attributable to the database being unreachable.
2. **Given** the database node is down, **When** a sender injects a new message to a surviving node, **Then** the message is accepted and routed using the configuration already in effect, without waiting on the database.
3. **Given** the database node has rebooted and rejoined, **When** it comes back, **Then** mail flow is uninterrupted and no manual intervention is required to resume normal operation.

---

### User Story 2 - No observability data is lost during a database outage (Priority: P1)

While the database is unreachable, the cluster continues producing delivery, bounce, feedback, DMARC, rspamd, audit, worker-error and probe events. The operator expects every one of these to appear in the logs/bounces/feedback/DMARC/dashboard views once the database recovers — nothing silently dropped, nothing double-counted.

**Why this priority**: Deliverability work depends on complete, trustworthy records. A gap or duplicate in the mail history during an outage would corrupt bounce handling, suppression decisions, and reporting. Durability of the event record is as important as mail flow.

**Independent Test**: With injection load running, take the database down for several minutes, then restore it. Compare the count and identity of events produced during the window against what ultimately lands in storage: every event present exactly once.

**Acceptance Scenarios**:

1. **Given** the database is unreachable, **When** mail events are produced on surviving nodes, **Then** those events are retained in durable buffering and none are discarded.
2. **Given** buffered events exist, **When** the database recovers, **Then** all buffered events are written to storage automatically within a bounded time, with no operator action.
3. **Given** events are replayed after recovery, **When** the same event would be written more than once (e.g. a node restarted mid-replay), **Then** storage ends with exactly one copy of each event (idempotent replay).
4. **Given** a sustained outage that approaches the buffer's capacity limit, **When** the backlog grows beyond a safe threshold, **Then** operators are alerted and the system applies backpressure rather than silently losing events.

---

### User Story 3 - Control-plane leadership fails over automatically (Priority: P1)

Exactly one node is responsible for applying configuration (compiling the policy and reloading the MTA). When that node dies, another node takes over the responsibility automatically, and the departed node is prevented from applying configuration even if it comes back confused. Operators never see two nodes fighting over configuration.

**Why this priority**: Configuration apply is a single-writer operation by design (Principle V — deterministic, previewable policy generation). Without coordinated, fenced leadership, a node failure either freezes configuration management entirely or, worse, lets two nodes apply conflicting policy. Both are unacceptable in an HA deployment.

**Independent Test**: Identify the current leader, hard-stop it while a configuration apply is pending, and confirm leadership moves to a surviving node within a bounded time, the pending apply resolves cleanly (fully applied or cleanly abandoned — never partial), and the old node cannot apply configuration after it returns until it legitimately re-acquires leadership.

**Acceptance Scenarios**:

1. **Given** a 3-node cluster with one leader, **When** the leader node is stopped, **Then** a surviving node becomes leader within a bounded failover time and configuration management continues.
2. **Given** a leader has been deposed, **When** the old leader process resumes and attempts to apply configuration, **Then** the attempt is refused (fencing) until it re-acquires leadership legitimately.
3. **Given** a network split isolates one node from the other two, **When** each side evaluates leadership, **Then** at most one node (on the majority side) holds leadership; the minority side refuses to apply configuration (no split-brain).
4. **Given** the leadership mechanism itself, **When** the database node is the one that fails, **Then** leadership election is unaffected because it does not depend on the database.

---

### User Story 4 - Single-node deployment is unchanged (Priority: P2)

An existing operator who runs iris-rs on one node upgrades to this release and changes nothing about their deployment. Everything behaves exactly as before — same configuration, same behavior, no new required services, no new mandatory settings.

**Why this priority**: Functional parity is non-negotiable (Principle I), and the large majority of deployments are single-node. Clustering must be strictly opt-in; a regression for single-node users would be a worse outcome than not shipping clustering at all.

**Independent Test**: Run the existing single-node test and quickstart suites unchanged against this release; all pass with no configuration changes.

**Acceptance Scenarios**:

1. **Given** a single-node deployment with no cluster settings, **When** iris-rs starts, **Then** it runs as today — it is its own leader, writes directly to the database, and requires no quorum or peers.
2. **Given** a single-node deployment, **When** the existing feature set is exercised, **Then** behavior is identical to the pre-cluster release (parity).

---

### User Story 5 - Cache/stream backend survives a node loss (Priority: P2)

The shared event bus and caches are spread across the nodes. When one of those backend members fails, the event bus stays available and ingestion continues; no events are lost and the cluster self-heals when the member returns.

**Why this priority**: The event bus is the path every observability event travels and the proposed durable buffer for US2. If it cannot survive a single-node loss, US1 and US2 cannot hold. It is P2 only because it is enabling infrastructure rather than a directly operator-visible outcome.

**Independent Test**: With ingestion load running, fail one backend member, confirm the event bus stays writable/readable and ingestion continues, then restore the member and confirm it rejoins cleanly.

**Acceptance Scenarios**:

1. **Given** a clustered event bus under load, **When** one member is stopped, **Then** writes and reads continue (after at most a brief, automatic failover) and no acknowledged events are lost.
2. **Given** a member has recovered, **When** it rejoins, **Then** it resynchronizes automatically without operator action.

---

### User Story 6 - Operators can see cluster health (Priority: P3)

An operator can see, at a glance, which node is the current leader, whether every node is healthy and in the quorum, and whether there is an event backlog waiting to be written to the database (and roughly how large / how old).

**Why this priority**: Cluster failures are only safe if they are visible. This turns the invisible internal state (leadership, quorum, buffer backlog) into something an operator can monitor and act on, but the cluster can function without the view, so it is P3.

**Independent Test**: Query the cluster-health view on a healthy cluster, then during an induced database outage, and confirm it correctly reports the leader, each node's membership status, and a growing-then-draining event backlog.

**Acceptance Scenarios**:

1. **Given** a healthy cluster, **When** the operator opens the cluster-health view, **Then** it shows each node, which one is leader, and quorum status.
2. **Given** a database outage with a growing buffer, **When** the operator opens the view, **Then** it shows the backlog size and age and whether it is draining after recovery.

---

### Edge Cases

- **Simultaneous loss of quorum** (2 of 3 nodes fail): the surviving node refuses to apply configuration (no leader without a majority) but continues to accept and deliver mail and to buffer events; the cluster recovers when quorum is restored.
- **Database down longer than the buffer can hold**: the system must degrade predictably — alert, apply backpressure, and define which events (if any) are shed — rather than crash or silently drop. Exact retention bound is an assumption below, to be finalized in planning.
- **Replay interrupted midway** (recovering node dies during sync): replay resumes and still results in exactly-once persistence.
- **Configuration change attempted during a database outage**: operators may read current/applied configuration, but *changing* configuration requires the database; such attempts fail with a clear, non-destructive "control plane is in read-only/degraded mode" message rather than partially applying (see Assumptions).
- **Clock skew between nodes**: leadership and fencing must not rely on synchronized wall-clocks in a way that allows two simultaneous leaders.
- **Node rejoins with stale state** after a long absence: it must resynchronize before participating, and must not apply stale configuration.
- **Split-brain on the event bus** vs. the control plane: the two coordination concerns must not be able to disagree in a way that produces duplicate config applies or lost events.

## Requirements *(mandatory)*

### Functional Requirements

**Mail data plane (Postgres-independent)**

- **FR-001**: The system MUST continue accepting injected mail and delivering queued mail on all surviving nodes while the database is unreachable, including when the unreachable node is the one hosting the database.
- **FR-002**: Message acceptance and routing MUST operate from configuration already in effect on each node and MUST NOT block on database availability.
- **FR-003**: Loss of any single node MUST NOT stop mail flow on the remaining nodes.

**Durable event capture and sync**

- **FR-004**: While the database is unreachable, the system MUST durably retain every observability event it produces — delivery/mail records, bounces, DSN messages, feedback (ARF) reports, DMARC reports, rspamd results, audit entries, worker-error logs, and monitoring probe events — without discarding any.
- **FR-005**: When the database recovers, the system MUST automatically write all retained events to storage within a bounded time and with no operator action.
- **FR-006**: Event persistence MUST be idempotent — replay after an interruption MUST result in exactly one stored copy of each event, with no duplicates and no gaps.
- **FR-007**: The system MUST expose the current event backlog (count and age) and MUST alert and apply backpressure when the backlog exceeds a safe threshold, rather than silently losing events.

**Control-plane leadership**

- **FR-008**: The system MUST ensure that at most one node at any time is responsible for applying configuration (compiling policy and reloading/restarting the MTA).
- **FR-009**: Leadership selection MUST NOT depend on the database, so that loss of the database node does not prevent election or failover.
- **FR-010**: When the leader fails, a surviving node MUST assume leadership automatically within a bounded failover time.
- **FR-011**: A node that has lost leadership MUST be prevented (fenced) from applying configuration until it legitimately re-acquires leadership.
- **FR-012**: Leadership MUST require a majority (quorum); a node on the minority side of a network partition MUST NOT act as leader (no split-brain).
- **FR-013**: All nodes (leader or not) MUST continue to serve read APIs and participate in event ingestion as shared consumers while the cluster is healthy.
- **FR-014**: A pending configuration apply interrupted by a leader failure MUST resolve to a consistent outcome — either fully applied or cleanly abandoned — never a partial or corrupt applied state; the applied-config checksum invariant MUST hold after failover.

**Degraded-mode control plane**

- **FR-015**: While the database is unreachable, the system MUST allow operators to read current and applied configuration and to continue mail flow, and MUST refuse configuration *changes* with a clear, non-destructive message (read-only/degraded mode) rather than partially applying them (see Assumptions for rationale and the alternative deferred to planning).

**Parity & opt-in**

- **FR-016**: Single-node (non-cluster) deployment MUST remain the default and MUST behave identically to the pre-cluster release; clustering MUST be strictly opt-in via configuration.
- **FR-017**: In single-node mode the node MUST act as its own permanent leader, write directly to the database, and require no peers, quorum, or additional services.
- **FR-018**: The full existing feature set MUST retain exact functional parity in both single-node and clustered deployments.

**Security (unchanged guarantees)**

- **FR-019**: Secrets (mailbox and injection passwords, session/signing material) MUST remain encrypted at rest and MUST NOT be exposed in cluster coordination, buffering, or inter-node traffic in plaintext.
- **FR-020**: Role-based access control MUST remain enforced server-side on every node, identically to single-node mode.

**Observability of the cluster itself**

- **FR-021**: The system MUST expose cluster state to operators: each node's membership/health, which node is leader, quorum status, and event-backlog size and age.

### Key Entities *(include if feature involves data)*

- **Cluster Node**: a participating iris-rs instance; has an identity, a health/membership status, and a role (leader or follower). In single-node mode there is exactly one, always leader.
- **Leadership Term / Lease**: the time-bounded, fenced grant of config-apply authority to one node; carries a monotonically increasing term so stale leaders can be rejected.
- **Quorum / Membership View**: the agreed set of live nodes and whether a majority is present; gates leadership.
- **Buffered Event**: an observability event produced while the database is unreachable, retained durably with enough identity to persist it exactly once on recovery.
- **Sync Checkpoint**: the progress marker tracking which buffered events have been durably written to the database, enabling resumable, idempotent replay.
- **Cluster Health View**: the operator-facing projection of nodes, leader, quorum, and backlog.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: With a 3-node cluster under steady injection load, powering off the database-hosting node causes **zero** rejected injections and **zero** delivery stoppages attributable to database unavailability for the full duration of the outage.
- **SC-002**: Across a database outage of at least the supported buffer window (see Assumptions), **100%** of observability events produced during the outage appear in storage after recovery — exactly once, with zero loss and zero duplicates.
- **SC-003**: All buffered events are drained to storage within a bounded time after database recovery (target: the backlog is fully synced within minutes of recovery under nominal load), with no operator action.
- **SC-004**: Control-plane leadership fails over to a surviving node within a bounded time (target: well under one minute) after a leader is lost, and during any failover **at most one** node ever applies configuration (zero double-applies observed across the test suite).
- **SC-005**: During a network partition, leadership is held by **at most one** node (the majority side); the minority side performs zero configuration applies.
- **SC-006**: The existing single-node test, parity, and quickstart suites pass **unchanged** against this release with no configuration changes.
- **SC-007**: The cluster tolerates the loss of any **one** node (of three) with no mail-flow downtime and no event loss.
- **SC-008**: Operators can determine the current leader, each node's quorum/health status, and the event-backlog size/age from the cluster-health view at any time, including mid-outage.

## Assumptions

- **Cluster size & fault tolerance**: default topology is **3 nodes tolerating 1 simultaneous failure** (majority quorum = 2). Larger odd-sized clusters are allowed; even sizes and quorum tuning are a planning concern. A 2-of-3 loss is explicitly a degraded state (mail + buffering continue; no config apply).
- **Durable buffer substrate**: the clustered, replicated event bus/cache already present in the deployment is assumed to be the durable buffer for unsynced events (it survives a single-node loss), rather than requiring a new storage system. The buffer window is therefore bounded by that substrate's retention/capacity; the **target is to survive a single node/OS-restart outage (order of minutes to tens of minutes)**, with alerting and backpressure beyond that. The exact bound and whether disk-backed spill is needed is to be finalized in planning.
- **Control-plane writes during a database outage**: the default is a **read-only/degraded control plane** — mail flow and event capture continue, operators can read configuration, but configuration *changes* require the database and are refused cleanly until it returns. Making config changes themselves survive a full database outage (e.g. replicating config through the consensus log) is a larger alternative deliberately **deferred to planning** (item 4 of the original request), not assumed here.
- **Postgres topology**: this spec requires only that *loss of the database node must not stop mail flow or lose events*; whether that is achieved by a single database instance plus buffered-write tolerance, or by a replicated/HA database, is an implementation decision for planning. The requirements are written to hold under either choice.
- **Coordination mechanism**: the spec requires Postgres-independent, fenced, quorum-based leadership but does **not** mandate a specific algorithm or library; evaluating consensus options (e.g. an embedded Raft implementation vs. a lease on the clustered cache vs. gossip-based membership) with their trade-offs is a planning/research deliverable.
- **Scope boundary**: KumoMTA's own internal clustering/queue mechanics are out of scope; this feature covers iris-rs's control plane, event ingestion/persistence, and node coordination only. "Mail keeps flowing" means iris-rs does not become the thing that stops it.
- **Validation vehicle**: the feature is validated by the 3-node end-to-end harness drafted in `tests/e2e-cluster/PLAN.md` (iris + kumomta + Valkey per node, Postgres on one node, behind a load balancer), exercising database-node loss, cache/stream failover, leader failover with fencing, and buffer-and-sync with no loss.

## Dependencies

- Clustered event-bus/cache support in the deployment (already added: the event-bus client can address a clustered backend; single-node remains default).
- A multi-node deployment topology and the end-to-end harness (`tests/e2e-cluster/PLAN.md`) for validation.
- The existing event-ingestion pipeline (shared-consumer model) and the deterministic policy-apply flow, which this feature makes leader-coordinated and outage-tolerant without changing their observable behavior.
