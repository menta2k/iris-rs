# Feature Specification: Cluster-wide Configuration Propagation

**Feature Branch**: `003-config-propagation`

**Created**: 2026-12-22

**Status**: Draft

**Input**: User description: "iris-rs cluster-wide configuration propagation — a config change applied on the leader must reach every node's kumod so all nodes serve consistent mail configuration; the rendered policy is node-parameterized (shared desired state ⊕ node identity) with secret material (DKIM keys) materialized per node; config changes are disallowed while Postgres is offline." Full design evaluation: `docs/cluster-config-propagation-eval.md`.

## Overview

In a multi-node iris-rs cluster, configuration apply is already a single-writer, fenced, leader-only
operation (feature 002), but it only updates the **leader's** local kumod — the other nodes keep
their old on-disk policy, and a rejoining or newly added node boots with stale or missing
configuration. This feature makes a configuration change made on the leader **converge on every
node's kumod**, so the whole cluster serves consistent mail configuration.

The central realization is that the rendered kumod policy is **not identical across nodes**: it is a
function of cluster-shared desired state combined with each node's own identity (its listeners, the
egress IPs it owns, its proxy endpoint). Propagation therefore has three distinct planes — shared
desired state (propagates), node identity (stays per-node), and secret material such as DKIM private
keys (materialized on each node, never shipped in the clear).

Postgres is the single source of truth for desired state. Per an explicit maintainer decision,
**configuration changes are not allowed while Postgres is offline** — only the mail data plane (which
delivers from the already-applied on-disk policy) and event buffering must survive a database outage.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - A config change reaches every node (Priority: P1)

An operator applies a configuration change (e.g. a new routing rule or egress pool) on the cluster.
Every node's kumod begins serving the new configuration shortly afterward, without the operator
touching each node. The change takes effect cluster-wide, consistently.

**Why this priority**: This is the core gap and the whole point of the feature. Without it, a cluster
silently runs divergent configuration — only the leader honors a change — which is worse than
single-node.

**Independent Test**: On a healthy 3-node cluster, apply a routing/pool change via the API; inject a
message at each node and confirm all three route it the new way, and that cluster status shows every
node at the new configuration epoch.

**Acceptance Scenarios**:

1. **Given** a healthy N-node cluster all at config epoch E, **When** the operator applies a change on
   the cluster, **Then** within a short, bounded time every node is at epoch E+1 and its kumod serves
   the new configuration.
2. **Given** a change has been published at epoch E+1, **When** a node has not yet adopted it, **Then**
   cluster status reports that node as behind (drift is visible), and it converges without operator
   action.
3. **Given** two config changes applied in quick succession, **When** nodes reconcile, **Then** every
   node ends at the latest epoch and none regresses to an earlier one.

---

### User Story 2 - Each node serves its own identity (Priority: P1)

Because listeners and egress routing are node-specific, each node must render the shared configuration
**against its own identity**: it binds its own listener addresses and MX/EHLO hostname, and for egress
it binds an IP it owns directly while reaching IPs owned by other nodes through those nodes' proxies.
A node declares its identity in its own local configuration and registers it with the cluster so other
nodes can route to it.

**Why this priority**: Propagating one shared blob verbatim would give every node the wrong listeners
and the wrong direct-vs-proxy egress decision. Node-parameterized rendering is a correctness
prerequisite for US1 to be meaningful in a real cluster.

**Independent Test**: With the same shared configuration adopted on all nodes, confirm each node's
kumod binds its own address/hostname (not the leader's); with a real proxy and two egress IPs owned by
different nodes, confirm a message injected on the IP's non-owner node egresses via the owner node's
proxy while the owner binds it directly.

**Acceptance Scenarios**:

1. **Given** three nodes with distinct listener binds/hostnames, **When** all adopt the same shared
   configuration, **Then** each node's kumod listens on its own address with its own EHLO identity.
2. **Given** egress IP X is owned by node A, **When** node B must emit from IP X, **Then** node B routes
   through node A's proxy (SOCKS5) and node A binds X directly.
3. **Given** a node self-declares its identity at startup, **When** it registers with the cluster,
   **Then** the cluster records it and other nodes can render egress that targets it.
4. **Given** two nodes declare ownership of the same egress IP, **When** the second registers, **Then**
   the conflict is rejected and surfaced in cluster status rather than producing inconsistent policy.
5. **Given** a node re-registers its identity, **When** the registration is processed, **Then** it can
   update node facts (owned IPs, binds) but cannot rewrite operator-owned intent such as which pool an
   IP serves.

---

### User Story 3 - DKIM (and other secrets) replicated to every signing node (Priority: P2)

When an operator creates a DKIM signer, the private key is generated once and stored encrypted. Every
node that must sign gets the key file placed locally so its kumod can sign — and the key material
never travels across nodes or appears in any log or cache in the clear. Signatures produced on any
node verify against the single public key published in DNS.

**Why this priority**: Without the key present locally, a node either cannot sign or signs with the
wrong key; but it must be delivered without ever exposing plaintext key material — a security
requirement. Needed for DKIM-signing clusters, hence just below the core propagation stories.

**Independent Test**: Add a DKIM signer; confirm each node materializes the key file locally and
produces a signature that verifies against the one DNS public key; confirm by inspection that the
private key never appears in the consensus log, the cache, or any inter-node payload.

**Acceptance Scenarios**:

1. **Given** a new DKIM signer, **When** nodes adopt the configuration that references it, **Then** each
   node has the private key file present locally (restricted permissions) before the referencing policy
   goes live.
2. **Given** a message signed on node A and the same domain signed on node B, **When** both signatures
   are verified against the published public key, **Then** both verify (one shared key, not per-node
   keys).
3. **Given** a key rotation (new selector), **When** the rotation is applied, **Then** the new key is
   provisioned on every node first and only then does the policy referencing the new selector activate.
4. **Given** any propagation path (consensus log, cache, inter-node messages), **When** inspected at any
   time, **Then** no plaintext private key material is present.

---

### User Story 4 - Config apply is refused while Postgres is offline (Priority: P2)

While the database is unavailable, an attempt to apply a configuration change is cleanly refused with a
clear error and changes **nothing** — no node's kumod is touched and no partial state is left behind.
Meanwhile mail continues to flow on every node from the configuration already in effect.

**Why this priority**: This is the safety boundary that the whole propagation model rests on (Postgres
as single source of truth) and it closes a real correctness bug where the current apply could advance
the leader's kumod before recording to the database.

**Independent Test**: Stop Postgres; attempt a config apply and confirm it is refused with a dependency
error and no kumod anywhere changed; confirm mail still flows; restore Postgres and confirm the same
apply now succeeds and propagates to all nodes.

**Acceptance Scenarios**:

1. **Given** Postgres is unreachable, **When** an operator attempts a config apply, **Then** it is
   refused with a clear dependency error and no node's policy or kumod is modified.
2. **Given** Postgres is unreachable, **When** nodes continue operating, **Then** mail delivery and
   event buffering continue uninterrupted on every node.
3. **Given** Postgres recovers, **When** the operator re-attempts the apply, **Then** it succeeds and
   converges on all nodes.

---

### User Story 5 - Self-healing convergence and drift visibility (Priority: P3)

A node that was down during a change, or a brand-new node joining the cluster, catches up to the
current configuration automatically — adopting the latest shared state and materializing any secrets it
needs — before it reports itself healthy. Operators can see, per node, which configuration epoch each
node has adopted, so configuration drift is never hidden.

**Why this priority**: Makes the cluster operationally robust and observable, but the cluster is already
correct for the steady-state cases covered by US1–US4; this hardens failure/membership-change paths.

**Independent Test**: Kill a node, apply a change, bring the node back; confirm it converges to the
current epoch and materializes any new secrets with no manual action, and that cluster status shows its
catch-up state during and after.

**Acceptance Scenarios**:

1. **Given** a node rejoins after missing one or more changes, **When** it comes up, **Then** it
   converges to the current configuration epoch without operator action.
2. **Given** a node is still catching up, **When** its status is queried, **Then** it is reported as
   "config: catching up" and continues to serve read APIs while doing so.
3. **Given** a newly added node, **When** it joins, **Then** it reaches the current configuration and
   has its required secrets materialized before it reports healthy.
4. **Given** any node, **When** cluster status is viewed, **Then** each node's adopted configuration
   epoch (and a change identifier/checksum) is visible.

---

### User Story 6 - Rolling application with no cluster-wide mail gap (Priority: P3)

Some configuration changes (those affecting listeners) require a full MTA restart on a node, which
briefly drops in-flight connections on that node. When such a change propagates, nodes apply it in a
staggered, health-checked sequence rather than all at once, so the cluster as a whole never loses mail
intake at the same moment.

**Why this priority**: Protects mail-flow continuity during disruptive changes; valuable but only
relevant for the subset of changes that force a restart.

**Independent Test**: Apply a listener-affecting change; confirm nodes restart one at a time
(health-checked between) and that at no instant are all nodes simultaneously down for intake.

**Acceptance Scenarios**:

1. **Given** a change that forces an MTA restart, **When** it propagates across N nodes, **Then** at
   most one node restarts at a time and each is confirmed healthy before the next proceeds.
2. **Given** a change that only requires a hot reload, **When** it propagates, **Then** nodes apply it
   without a restart.
3. **Given** a node fails to come back healthy after its restart, **When** the rollout is in progress,
   **Then** the rollout halts rather than continuing to restart remaining nodes, and the condition is
   visible to operators.

---

### Edge Cases

- **Leadership change mid-publish**: if leadership moves while a change is being published, fencing
  (epoch monotonicity) MUST ensure no node adopts a configuration from a deposed leader and no node
  regresses to an earlier epoch.
- **Kick lost**: if the prompt convergence signal is missed, the periodic reconcile MUST still bring
  nodes to the current epoch (the kick is an optimization, not the sole trigger).
- **Secret missing at adopt time**: if a node cannot materialize a required key (e.g. decrypt fails),
  it MUST NOT activate the referencing policy with a wrong/stale key; it MUST surface the error.
- **Version skew during rolling upgrade**: if a node runs an older binary than the configuration's
  declared policy format requires, it MUST refuse to render that configuration rather than produce a
  divergent policy.
- **Conflicting node identity**: two nodes claiming the same egress IP MUST be rejected and surfaced,
  not silently rendered.
- **Node registry vs intent**: a node re-declaring its facts MUST NOT be able to overwrite
  operator-assigned intent (pool membership, routing).
- **Single-node mode**: with clustering disabled, the sole node is the leader and behavior MUST be
  exactly as today (apply → local render → reload/restart), with none of the above machinery observable.

## Requirements *(mandatory)*

### Functional Requirements

**Propagation core**

- **FR-001**: A configuration change applied on the cluster MUST converge on every node's kumod, not
  only the leader's.
- **FR-002**: Postgres MUST be the single source of truth for shared desired state; the applied shared
  desired-state snapshot MUST carry a monotonic configuration epoch.
- **FR-003**: Every node (including the leader) MUST adopt a newly published configuration by reconciling
  against the stored shared desired state when its epoch advances; the leader MUST NOT be a special case
  that installs to kumod inline.
- **FR-004**: Nodes MUST converge promptly via a push/"kick" signal and MUST also reconcile periodically
  as a backstop so a missed signal still results in convergence.
- **FR-005**: A node MUST adopt configuration epoch E only if E is greater than or equal to its
  last-adopted epoch (per-node fencing; no regression).

**Apply-as-publish and Postgres dependency**

- **FR-006**: Applying configuration MUST be refused while Postgres is unreachable, with a clear
  dependency error, and MUST NOT modify any node's policy or kumod (no partial application).
- **FR-007**: The leader MUST record the shared desired-state snapshot to the database as a precondition
  that gates any kumod mutation (correcting the prior order where the local kumod was written before the
  database record).
- **FR-008**: Loss of Postgres MUST NOT interrupt mail delivery (which runs from the on-disk policy) or
  event buffering on any node.
- **FR-009**: Config apply MUST remain leader-only and fenced (quorum-backed leadership + monotonic epoch),
  as established in feature 002.

**Node-parameterized rendering (plane ②)**

- **FR-010**: Each node MUST render its own kumod policy locally from the shared desired state combined
  with its own node identity; the system MUST NOT assume one rendered policy is valid on all nodes.
- **FR-011**: A node's identity (its listener binds, MX/EHLO hostname, spool paths, the egress IPs it
  owns, and its proxy endpoint) MUST be declared in that node's own local configuration.
- **FR-012**: A node MUST register its declared identity with the cluster at startup by proposing it to
  the leader; the leader MUST validate and persist it to a cluster node registry that is part of the
  shared state visible to all nodes.
- **FR-013**: Listener configuration MUST be node-scoped (moved out of the cluster-shared snapshot), so
  each node binds its own listeners and hostname.
- **FR-014**: Egress source generation MUST be node-relative: a node that owns an egress IP MUST bind it
  directly; any other node MUST emit from that IP through the owning node's proxy. This replaces the
  prior single global proxy decision per egress identity.
- **FR-015**: The leader MUST reject a node-identity registration that conflicts with another node (e.g.
  two nodes claiming the same egress IP) and surface the conflict in cluster status.
- **FR-016**: Node self-declared facts (owned IPs, binds) MUST be kept separate from operator-owned
  intent (which pool an egress IP serves, routing rules); a node re-registering MUST NOT be able to
  change operator intent.

**Secret material (plane ③)**

- **FR-017**: Secret material a policy depends on (DKIM private keys, proxy/relay credentials) MUST be
  generated once centrally and stored encrypted at rest; nodes MUST NOT each generate their own.
- **FR-018**: Each node MUST materialize required secret files locally (with restricted file permissions)
  by decrypting from the encrypted store when it adopts a configuration epoch.
- **FR-019**: Plaintext secret material MUST NEVER appear in the consensus log, the cache, or any
  inter-node payload.
- **FR-020**: A required secret MUST be present on a node before the policy referencing it is activated;
  secret rotation MUST be two-step (provision everywhere, then activate the referencing policy).
- **FR-021**: If a node cannot materialize a required secret, it MUST NOT activate the referencing policy
  with a stale/wrong secret and MUST surface the failure.

**Rolling application and observability**

- **FR-022**: A change that forces an MTA restart MUST be applied across nodes in a staggered,
  health-checked sequence (at most one node restarting at a time) so the cluster never loses intake on
  all nodes simultaneously; reload-only changes MUST NOT trigger a restart.
- **FR-023**: If a node fails to return healthy after its restart, the rollout MUST halt rather than
  proceed to restart remaining nodes, and the condition MUST be visible to operators.
- **FR-024**: Cluster status MUST report, per node, its adopted configuration epoch and a change
  identifier (checksum), and MUST flag a node still converging as "config: catching up".
- **FR-025**: A rejoining or newly added node MUST converge to the current configuration epoch and
  materialize its required secrets automatically, before reporting itself healthy; while catching up it
  MAY serve read APIs.

**Determinism and version safety**

- **FR-026**: The applied configuration MUST carry a policy-format version; a node whose binary is older
  than a configuration's required policy format MUST refuse to render that configuration rather than
  produce a divergent policy.
- **FR-027**: Policy generation MUST remain deterministic, previewable, and lint-gated; an invalid
  policy MUST never be written or activated on any node.

**Parity and safety (carried from feature 002 / constitution)**

- **FR-028**: Single-node (non-cluster) deployment MUST remain the default and behave exactly as today
  (no reconcile loop, kick, registry, or rolling orchestration observable); the sole node is the leader.
- **FR-029**: RBAC MUST remain enforced server-side on every node, identically to single-node mode.
- **FR-030**: Secrets MUST remain AES-GCM-encrypted at rest and MUST NOT be logged or returned in API
  responses; the inter-node channel MUST remain authenticated and encrypted.

### Key Entities *(include if feature involves data)*

- **Shared Configuration Snapshot**: the cluster-wide desired state (routing rules, egress pools, TLS
  policies, inbound rules, DKIM signer definitions referencing key paths, the egress-IP→owner map),
  stamped with a monotonic configuration epoch and a policy-format version. The unit that propagates.
- **Node**: a cluster member's identity and topology — name, status, listener binds + MX/EHLO hostname +
  spool paths, the egress IPs it owns, its proxy endpoint, and its last-adopted configuration epoch.
  Self-declared, leader-validated, part of shared state.
- **Egress IP Ownership**: the association of each egress IP with the node that physically hosts it
  (self-declared fact), distinct from which pool the IP serves (operator intent).
- **Secret Material**: encrypted-at-rest key/credential (e.g. a DKIM private key for a domain/selector)
  generated once centrally and materialized to a local file path on each node that needs it.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: After an operator applies a configuration change on a healthy cluster, every node serves
  the new configuration within a short, bounded time (target: 10 seconds), with no operator action on
  individual nodes.
- **SC-002**: After any single node fails or restarts during or after a change, the cluster converges to
  one consistent configuration epoch with zero nodes left on an older epoch and no conflicting policy.
- **SC-003**: Configuration apply attempted while the database is offline is refused 100% of the time
  with no partial application, and mail delivery on every node continues uninterrupted during the outage.
- **SC-004**: A DKIM signature produced on any node verifies against the single published public key, and
  inspection of all propagation paths finds zero occurrences of plaintext private key material.
- **SC-005**: A rejoining or newly added node converges to the current configuration and reports healthy
  automatically (target: within 30 seconds of rejoining), with no manual intervention.
- **SC-006**: During a restart-forcing change, at no instant are all nodes simultaneously unable to
  accept mail; at most one node is restarting at a time.
- **SC-007**: Operators can determine each node's adopted configuration epoch and catch-up state from the
  cluster-health view at any time, including mid-rollout.
- **SC-008**: In single-node mode, behavior is byte-for-byte unchanged from before this feature
  (functional parity), verified by the existing single-node test suites remaining green.

## Assumptions

- The N-node cluster topology, leader election, fencing (epoch compare-and-set), event buffering, and the
  authenticated/encrypted inter-node channel from feature 002 are in place and are the foundation this
  builds on.
- Each node runs its own kumod that delivers mail from a local on-disk policy independent of iris and
  Postgres (feature 002, FR-001/002).
- Configuration changes during a Postgres outage are **out of scope by explicit decision** — the system
  disallows them rather than buffering/propagating them during the outage.
- A node is trusted to self-declare its own machine facts (its NICs, binds); the leader validates for
  conflicts but does not independently discover a node's hardware.
- The DKIM public key is published once per domain/selector in external DNS and is not an artifact this
  feature distributes.
- kumod reloads policy on signal and requires a restart for listener/spool changes (the reload-vs-restart
  distinction already modeled by the dual checksum).

## Out of Scope

- Propagating or buffering configuration changes while Postgres is offline (explicitly disallowed).
- Changing KumoMTA's own internal clustering.
- Outbound VERP envelope rewrite (tracked separately).
- Replicated/HA Postgres topology (single instance with buffered-write tolerance per feature 002, D5).

## Dependencies

- Feature 002 (cluster HA): leadership/quorum, epoch fencing on `config_state`, Valkey cluster, event
  buffering, inter-node channel.
- `docs/cluster-config-propagation-eval.md` (design evaluation and the maintainer decisions encoded here).
- `docs/cluster-egress-kumo-proxy.md` (node-relative egress via kumo-proxy).
