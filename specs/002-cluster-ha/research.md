# Phase 0 Research: Cluster High Availability

Resolves the architectural decisions the spec deferred (its Assumptions) plus the supporting
unknowns surfaced by the Constitution Check. Format per decision: **Decision / Rationale /
Alternatives considered**.

---

## D1 — Coordination & single-writer election

**Decision**: Use **Raft via the `openraft` crate** as a new `iris-cluster` crate. Raft provides
leader election, quorum, and a replicated log. We run a tiny state machine holding only cluster
metadata: current **term**, **leader node id**, cluster **membership**, and the **last-applied
config epoch/checksum**. The config-apply path is gated on "am I the Raft leader for term T?" and
stamps the applied config with T as a **fencing token**; a deposed leader's apply is rejected by an
epoch compare-and-set (see D4). Raft log + snapshots live in a per-node embedded store (redb/sled),
never in Postgres or Valkey.

**Rationale**:
- It is the only candidate that is simultaneously **Postgres-independent** (FR-009), gives a **hard
  single-leader guarantee with fencing** (FR-008/011), handles **split-brain by majority quorum**
  natively (FR-012), and leaves us a **replicated log** we can later extend to replicate config
  changes through an outage (the deferred US in the spec).
- `openraft` is the maintained, async/Tokio-native Rust Raft library; we supply storage + network
  adapters, which fits the existing axum/Tokio stack.
- Terms are monotonic → a natural fencing token with no reliance on synchronized clocks (edge case
  in spec).

**Alternatives considered**:
- **Postgres advisory lock** — *rejected by the spec itself*: the lock lives on the node that may
  die; losing the Postgres node would also lose the ability to elect, violating FR-009.
- **Valkey lease (SET NX PX + INCR fencing token / Redlock)** — *rejected as primary*. Lighter and
  reuses infra, but correctness of a lock during Valkey-cluster failover is contested (clock/TTL
  based; the Kleppmann critique applies unless the fenced resource strictly rejects stale tokens).
  It couples leadership correctness to the cache tier and gives weaker guarantees than consensus.
  *Kept as a documented fallback* if embedding Raft proves too heavy for an interim milestone — the
  fencing-token wiring in D4 is identical, so a later swap is contained.
- **Gossip membership (foca/chitchat, memberlist-style)** — *rejected as the elector*. Excellent
  for failure detection/membership (AP), but it is not consensus and does not by itself yield a
  single leader; it would still need a separate election. May be adopted later purely for faster
  failure detection feeding Raft.

**Open implementation notes** (for tasks): define Raft RPC as internal node-to-node endpoints on
the existing axum server (append-entries, vote, snapshot); node identity + peer list from config;
tune election/heartbeat timeouts to hit the <60 s failover target (SC-004) comfortably.

---

## D2 — Durable event buffer during a Postgres outage

**Decision**: **Ack-gated Valkey-Streams consumer groups.** Ingestion workers already consume each
stream via a consumer group; change the contract so a stream entry is **XACK-ed only after its
Postgres write succeeds**. While Postgres is down, unacked entries remain in the group's Pending
Entries List (PEL); on recovery, `XAUTOCLAIM`/`XREADGROUP` re-delivers them and they are written.
The clustered (HA) Valkey **is** the durable buffer. Persistence is made **idempotent** via a stable
per-event id and upsert-on-conflict (D3), so re-delivery after an interruption yields exactly-once
storage (FR-006).

**Rationale**:
- Reuses the existing consumer-group pipeline — minimal new machinery, consistent with Principle VI.
- Valkey Cluster is already HA (survives a single-member loss, FR of US5), so the buffer inherits
  that durability without a new storage system.
- Backlog is directly observable as **PEL depth + age**, which is exactly the metric FR-007 / US6
  require for alerting and backpressure.

**Alternatives considered**:
- **Dedicated transactional outbox (per-node durable store)** — *rejected as primary*. Decouples
  from Valkey retention and would survive even Valkey loss, but adds a new per-node store, more
  code, and cross-node ordering/dedup complexity. **Retained as the escalation path** if the
  required buffer window must exceed what Valkey memory can hold (then: disk-backed spill / outbox).
- **Write to Postgres synchronously and fail the ingest when it's down** — *rejected*: violates
  FR-004 (events would be lost or the pipeline would stall/crash).

**Risks & mitigations** (for tasks):
- **Stream trimming can drop unacked entries**: `XADD … MAXLEN` trims by length regardless of the
  PEL, so aggressive capping could silently delete buffered-but-unacked events. Mitigation: do not
  length-trim below the configured buffer window; trim by acknowledged position only; size streams
  for the target window; alert as PEL approaches capacity (backpressure per FR-007).
- **Poison events** (an entry that always fails to persist for non-outage reasons) must not wedge
  the PEL forever: cap delivery attempts and divert to `worker_error_logs` + a dead-letter stream,
  so one bad event cannot masquerade as an outage backlog.

---

## D3 — Idempotent persistence (exactly-once replay)

**Decision**: Every buffered event carries a **stable unique id** (the KumoMTA event id where
present, else a deterministic hash of the immutable envelope fields); Postgres writes are **upserts**
(`INSERT … ON CONFLICT (event_id) DO NOTHING`, or `DO UPDATE` only for late-arriving enrichment)
keyed on a unique index over that id per event table.

**Rationale**: Makes replay after a mid-sync node death converge to exactly one row (FR-006, SC-002)
without distributed transactions. Pairs with D2's ack-gating: at-least-once delivery + idempotent
write = effectively exactly-once.

**Alternatives considered**: two-phase commit across Valkey+Postgres (rejected — heavy, no real
support); dedup table of processed ids (rejected — the unique index on the event table already is
the dedup).

---

## D4 — Fencing the config-apply path

**Decision**: Add an **`epoch` (monotonic) column to `config_state`**. The apply flow, immediately
before writing the generated policy and reloading kumod, (a) confirms local Raft leadership for the
current term, and (b) performs a **compare-and-set**: write the new applied-config row only if its
epoch is the current Raft term and strictly greater than the stored epoch. A deposed leader running
stale code therefore cannot apply — its CAS fails. The reload/restart step is only invoked after a
successful CAS.

**Rationale**: Satisfies FR-011/FR-014 — "at most one applier" and "no partial/corrupt applied
state after failover" — using the database row as the fenced resource and the Raft term as the
fencing token. Policy *generation* (Principle V, deterministic/previewable) is untouched; only the
*commit* is guarded.

**Alternatives considered**: relying on leadership check alone without DB CAS (rejected — a slow
deposed leader could still write between losing leadership and noticing); file-lock on the kumod
policy path (rejected — doesn't coordinate across nodes).

---

## D5 — Postgres topology

**Decision**: **Single Postgres instance + buffered-write tolerance** for this feature. Replicated/HA
Postgres (Patroni / streaming replication) is documented as an **optional, orthogonal operator
add-on**, not required by iris-rs.

**Rationale**: The spec requires only that *losing the Postgres node not stop mail or lose events*.
D2 already covers event durability during the outage, and the data plane is PG-independent (D6), so
a single instance meets every requirement. Adding Patroni would impose real operational weight for
no spec-required gain. The **control plane degrades read-only** during the outage (FR-015), which is
acceptable for a node/OS-restart-length window.

**Alternatives considered**: Patroni/streaming replication mandatory (rejected — unnecessary
complexity for the stated requirements; still offered to operators who want config-write
availability through a DB outage). Postgres on a replicated shared volume (rejected — split-brain /
fencing concerns worse than the app-level solution).

---

## D6 — Keeping the mail data plane Postgres-independent

**Decision**: Rely on the fact that **kumod delivers from the already-applied on-disk policy**, not
from Postgres. iris nodes must therefore (a) hold the compiled/applied policy locally (they already
write it for kumod) and (b) serve message **acceptance/routing decisions** from that applied state,
never a synchronous Postgres read on the hot path. Any per-request config lookup on the injection
path is served from the in-memory/applied snapshot; the suppression check uses the Valkey
write-through cache (already the design), not Postgres.

**Rationale**: Directly satisfies FR-001/FR-002/FR-003 — mail flow continues on surviving nodes with
no Postgres dependency. Confirms single-node parity: the same applied-snapshot path runs in both
modes.

**Alternatives considered**: per-injection Postgres read of routing rules (rejected — would couple
the hot path to the DB, violating FR-002).

---

## D7 — Secure inter-node channel (from Constitution Check VIII)

**Decision**: Raft RPC and any cluster gossip travel over an **authenticated, encrypted channel** —
mTLS between nodes, or a shared cluster secret (HMAC) over TLS — configured per deployment. No event
payloads, secrets, or config bytes cross the wire in plaintext. The cluster secret is provided via
env/secret manager (never in source), validated at startup like other secrets.

**Rationale**: Principle VIII — secrets encrypted at rest *and* not exposed in transit; clustering
must not open a plaintext lateral channel.

**Alternatives considered**: plaintext intra-VPC trust (rejected — violates security-by-default and
assumes a network posture iris-rs can't guarantee).

---

## D8 — Single-node parity shim

**Decision**: When clustering is disabled (default), `iris-cluster` runs in a **permanent-leader
shim**: the node is always leader at a fixed term, no Raft peers, no embedded store required, the
apply epoch CAS still runs (trivially, against itself), and ack-gated ingest has a single consumer.
No new services, settings, or quorum. This is the DEFAULT.

**Rationale**: FR-016/017/018 + SC-006 — exact parity, clustering strictly opt-in. The apply-guard
and ack-gating code paths are identical in both modes (just degenerate in single-node), which keeps
one code path to test and avoids a parity-risking fork.

**Alternatives considered**: a separate non-cluster code path (rejected — duplicate logic, parity
drift risk, violates "one tested path").

---

## Summary of resolved decisions

| # | Area | Decision |
|---|------|----------|
| D1 | Election | Raft (`openraft`), fenced by term; Valkey-lease is the fallback |
| D2 | Event buffer | Ack-gated Valkey-Streams consumer groups; outbox is the escalation |
| D3 | Exactly-once | Stable event id + upsert on unique index |
| D4 | Apply fencing | `config_state.epoch` compare-and-set under leadership |
| D5 | Postgres | Single instance + buffered tolerance; HA is optional add-on |
| D6 | Data plane | Serve routing/suppression from applied snapshot + Valkey, never hot-path Postgres |
| D7 | Inter-node security | mTLS / shared-secret, encrypted; no plaintext secrets in transit |
| D8 | Parity | Permanent-leader shim when cluster disabled (default) |

No `NEEDS CLARIFICATION` remain. Ready for Phase 1 design artifacts.
