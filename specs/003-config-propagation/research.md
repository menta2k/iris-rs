# Phase 0 Research: Cluster-wide Configuration Propagation

Decisions resolving the Technical Context and Constitution Check. Most were made up front by the
maintainer and are recorded here as the rationale of record. Format: **Decision / Rationale /
Alternatives considered.** Full narrative: `docs/cluster-config-propagation-eval.md`.

## D1 — Propagation mechanism: Postgres `config_state` as source of truth (Option A2)

**Decision**: Persist the shared desired-state snapshot + a monotonic epoch to Postgres `config_state`.
Every node (including the leader) runs a reconcile loop: when the stored epoch exceeds the node's
last-adopted epoch, adopt it, render locally, install. Prompt convergence via a Valkey pub/sub "kick";
a periodic reconcile tick is the backstop so a missed kick still converges.

**Rationale**: `config_state` already stores the applied policy + checksum + epoch; the maintainer
decision that *config changes are disallowed while Postgres is offline* makes Postgres the legitimate
single source of truth, so propagation may depend on it. Smallest correct change, self-healing for
rejoin/add, keeps the Raft log tiny (`{epoch, checksum}` only) and secret-free.

**Alternatives considered**: *Policy/snapshot in the Raft log* — rejected: log bloat + snapshot/compaction
burden, and it would carry bulk data the log was kept free of. *Raft-committed checksum + bytes in a
Valkey content store* (Option C) — rejected as unnecessary: it only buys propagation during a Postgres
outage, which is explicitly out of scope. *Leader fans out to each node directly* (Option D) — rejected:
re-implements replication by hand (membership tracking, partial-failure handling, ordering/fencing) that
Raft/epoch already provide, and is not self-healing.

## D2 — Rendering: each node renders locally (Architecture X)

**Decision**: Propagate the shared snapshot; each node renders its **own** policy from the snapshot
combined with its **own** node identity (listeners it owns, egress IPs it owns, its proxy endpoint).

**Rationale**: The rendered policy is node-parameterized — listeners bind each node's own
address/hostname, and egress is direct-vs-proxy **relative to the node** (verified in
`policy.lua.jinja`: listeners come from `l.bind/l.port/l.role`; `get_egress_source` branches on
`v.proxy_server`). Node facts (NICs, binds, owned IPs) belong to the node, so keeping them local avoids
a central registry of every node's hardware and matches the egress model cleanly.

**Alternatives considered**: *Leader renders one tailored policy per node and ships verbatim blobs*
(Architecture Y) — rejected: forces the leader to own facts it shouldn't (another node's interfaces),
makes `config_state` per-node, and makes the leader renderer-for-all. Its sole advantage (strict single
renderer) is better served by D3's version stamp.

## D3 — Determinism across node binary skew: policy-format version

**Decision**: Stamp a **policy-format version** into the applied snapshot/epoch. A node whose binary is
older than the snapshot's required policy format refuses to render that snapshot (stays on its prior
policy, reports "incompatible/catching up") rather than producing a divergent policy.

**Rationale**: With every node rendering locally (D2), a rolling upgrade could briefly mix template
versions. A monotone format version makes skew explicit and safe: newer snapshots are only rendered by
nodes that understand them. Preserves Constitution V determinism without centralizing rendering.

**Alternatives considered**: *Assume all nodes always run identical binaries* — rejected: false during a
rolling upgrade, the exact window where divergence would hurt. *Leader renders for everyone* — see D2.

## D4 — Apply becomes publish; Postgres write gates kumod

**Decision**: Reorder apply to: render → lint-gate → epoch CAS (fence) → **write snapshot to Postgres**
→ kick. The Postgres write is a precondition; **no kumod is touched until it succeeds**. If Postgres is
unreachable, the apply is refused with a dependency error and nothing changes. In cluster mode the
leader does not install to its own kumod inline — it publishes, then reconciles like every other node.

**Rationale**: Fixes a real bug: today `PolicyService::apply` calls `mta.apply_config` (writes/reloads
the local kumod) **before** `state.set` (records Postgres). Under D1 that could leave the leader's kumod
ahead of a record no node can read. Making the record the gate guarantees "published ⇒ reproducible by
every node," and unifies the leader with the reconcile path.

**Alternatives considered**: *Keep current order, best-effort record* — rejected: silent divergence on a
PG hiccup. *Two-phase prepare/commit across kumod+PG* — rejected: heavy, unnecessary given PG is the SoT.

## D5 — Node identity: self-declared locally, leader-registered, published as shared state

**Decision**: A node declares its identity (listener binds, MX/EHLO hostname, spool paths, owned egress
IPs, proxy `host:port`) in its **own local config**. At startup it **proposes** that identity to the
leader; the leader validates (rejecting conflicts such as two nodes claiming one egress IP) and persists
it to a new `cluster_nodes` registry that is part of shared state, so other nodes can render
node-relative egress and the Cluster Health page can show it. Listeners **move** from the shared snapshot
to node-scoped. Egress-IP **ownership** is a self-declared fact; which **pool** an IP serves stays
operator intent — kept separate so re-registration cannot rewrite intent.

**Rationale**: Each node is the authority on what it physically is; the leader is the authority on what
the cluster should do; Postgres holds both. Reuses leader-single-writer + Raft membership — no new trust
mechanism. Keeps NIC facts where they live.

**Alternatives considered**: *Operator hand-edits every node's binds/IPs in a central table* — rejected:
error-prone, drifts from reality. *Pure auto-detection of a node's egress IPs from its NICs* — rejected:
can't distinguish egress from management IPs; local config is explicit and reviewable.

## D6 — Secret material (DKIM etc.): generate once, store encrypted, materialize per node

**Decision**: Generate a DKIM key once (on the leader, when the signer is created), store it AES-GCM
encrypted in Postgres. Each node, when it adopts a snapshot epoch, materializes the required key file
locally at `key_path` with `0600` by decrypting from the store. Plaintext key material never enters the
Raft log, Valkey, or any inter-node payload. The key must be present before the policy referencing its
selector activates; rotation is two-step (provision the new key everywhere, then activate the policy).

**Rationale**: The policy references keys by **path** (verified: `key = '{{ d.key_path }}'`), so each
signing node needs the file locally. One key per (domain, selector) is required so signatures verify
against the single DNS-published public key — per-node keys would fail verification. Encryption-at-rest +
local materialize keeps the secret off every shared substrate (Constitution VIII).

**Alternatives considered**: *Replicate encrypted key bytes via Raft/Valkey* — rejected: puts key
material (even encrypted) on the shared substrate, grows the store, complicates rotation/compaction.
*Each node generates its own key* — rejected: signatures wouldn't verify against the one public key.

## D7 — Node-relative egress generation

**Decision**: `get_egress_source` renders relative to the rendering node: if the node **owns** an egress
IP, bind it directly (`source_address`); otherwise emit through the **owner node's** SOCKS5 proxy
(`socks5_proxy_server` = owner's proxy endpoint). The egress-IP→owner map comes from the `cluster_nodes`
registry (D5). Replaces today's single global `v.proxy_server` decision.

**Rationale**: This is what lets any node emit from any egress IP (shared pool) — the point of
kumo-proxy (`docs/cluster-egress-kumo-proxy.md`) — while the owner binds locally.

**Alternatives considered**: *Keep one global proxy decision per VMTA* — rejected: cannot express "direct
on the owner, proxied elsewhere," which is the whole cross-node egress requirement.

## D8 — Rolling application ordering

**Decision**: Reconcile adopts the new policy on every node, but installs are **staggered** for
restart-class changes (those that flip `init_checksum` → kumod restart): at most one node restarts at a
time, health-checked between; the rollout halts if a node doesn't return healthy. Reload-only changes
apply without a restart and need no strict serialization.

**Rationale**: A listener change restarts kumod and drops in-flight SMTP on that node; simultaneous
restarts would dip cluster-wide intake. The reload-vs-restart distinction is already modeled by the dual
checksum, so the orchestration keys off it.

**Alternatives considered**: *All nodes apply immediately* — rejected: cluster-wide mail gap on
restart-class changes. *Operator-driven manual rollout* — rejected: not self-healing, defeats automatic
convergence.

## D9 — Single-node parity

**Decision**: With clustering disabled (default), the sole node is the permanent leader; apply renders +
lint-gates + records `config_state` + installs locally exactly as today. No reconcile loop, kick,
registry, or rollout orchestration is observable. Node identity degenerates to the single node's local
config.

**Rationale**: Constitution I (parity) and the 002 single-node default. The new machinery is additive and
cluster-gated.

**Alternatives considered**: *A separate non-cluster code path* — rejected: duplicate logic; instead the
cluster path reduces to the single-node path when N=1 / `raft` off.

## Summary of resolved decisions

| # | Area | Decision |
|---|---|---|
| D1 | Propagation | Postgres `config_state` SoT + per-node reconcile + Valkey kick (Option A2) |
| D2 | Rendering | Each node renders locally (Architecture X) |
| D3 | Determinism | Policy-format version gates render on binary skew |
| D4 | Apply | Apply→publish; PG write gates kumod; refuse when PG down |
| D5 | Node identity | Self-declared local → leader-registered → shared `cluster_nodes` |
| D6 | Secrets | Generate once, encrypt at rest, materialize per node (never on the wire) |
| D7 | Egress | Node-relative direct-vs-proxy from the owner map |
| D8 | Rollout | Staggered, health-checked restart; reload-only is unserialized |
| D9 | Parity | Single-node unchanged; cluster path reduces to it at N=1 |
