# Research & Evaluation: Cluster-wide Configuration Propagation

**Status:** Draft for decision · **Date:** 2026-12-22 · **Scope:** iris-rs control plane
(feature 002-cluster-ha follow-up) · **Audience:** maintainers deciding the next cluster scenario

> **The question.** In an N-node iris-rs cluster, an operator changes configuration on one node
> (routing rules, egress pools, DKIM signers, TLS policy, inbound rules, listeners…). **What happens
> on the other nodes, and what is the best way to keep configuration consistent across all of them?**

> **Key correction (after review).** The rendered kumod policy is **not identical across nodes.** It
> is a function of `(cluster-shared desired state ⊕ this node's identity/topology)`. So the problem
> is not "ship one policy blob everywhere" — it splits into **three propagation planes** (§3), each
> with different consistency and secrecy requirements. This document was revised to reflect that.

> **Decision (maintainer, 2026-12-22): configuration changes are NOT allowed while Postgres is
> offline.** The *control plane* (making config changes) may hard-depend on Postgres; only the *data
> plane* (mail delivery from the on-disk policy + event buffering) must survive a PG outage. This
> resolves the central open question: Postgres is the single source of truth for desired state,
> propagation reconciles from it, and outage-time propagation is explicitly **out of scope**. It
> makes **Option A2 the answer** and removes the need for Option C (§7–§8).

---

## 1. What happens today (grounded in the code)

Config apply is already a **single-writer, fenced, leader-only** operation — solved by 002-cluster-ha:

- `PolicyService::apply` renders the desired policy, lint-gates it, chooses reload-vs-restart from the
  dual checksum, calls `MtaAdapter::apply_config`, records the result in `config_state`
  (`crates/iris-policy/src/apply.rs`).
- Apply is gated by `gate_apply(leadership, EpochStore)` — refuses unless this node is the
  quorum-backed leader; a monotonic epoch CAS on `config_state.epoch` fences a deposed leader
  (`crates/iris-cluster/src/apply_guard.rs`).
- Raft replicates only tiny metadata — `ClusterRequest::SetAppliedConfig { epoch, checksum }`
  (`crates/iris-cluster/src/raft/type_config.rs`). No policy content, no secrets, in the log.

**But delivery to kumod is local-only:**

```
LiveKumoMta::apply_config → write_policy(local on-disk path) → reload/restart the LOCAL kumod
                              (crates/iris-mta/src/live.rs)
```

The rendered content is stored once, in Postgres `config_state.content`
(`crates/iris-db/src/repo/outbound.rs`). **No follower reconcile loop exists.**

### The gap

> When the leader applies configuration, **only the leader's kumod gets the new policy.** The other
> N−1 nodes keep running whatever is on their local disk; a rejoining/new node boots stale and
> nothing converges it.

---

## 2. Why the policy is node-parameterized (verified in the template)

Two parts of `policy.lua.jinja` are inherently per-node, which is why verbatim replication of the
rendered bytes is wrong:

### 2a. Listeners (the `--#iris:init-begin/end` block)

```lua
kumo.start_esmtp_listener { listen = '{{ l.bind }}:{{ l.port }}', hostname = '{{ l.role or "mx" }}', ... }
...
kumo.start_http_listener { listen = '127.0.0.1:8000' }
```

Each node binds its **own** interface/IP and carries its **own** MX/EHLO `hostname` identity (and
potentially its own http-listener bind, spool paths). These differ node to node. They also sit in the
`init` block, so a change here flips `init_checksum` → a **restart** (drops in-flight SMTP on that
node), not a hot reload.

### 2b. Egress sources (`get_egress_source`) — intra-/cross-node routing

```lua
{%- if v.proxy_server %}
  socks5_proxy_server = '{{ v.proxy_server }}',  socks5_proxy_source_address = '{{ v.ip_address }}',
{%- else %}
  source_address = '{{ v.ip_address }}',
{%- endif %}
```

The direct-vs-proxied choice is currently one global decision per VMTA (`v.proxy_server`). For true
cluster egress (see `docs/cluster-egress-kumo-proxy.md`) it must be **node-relative**: the node that
physically **owns** an egress IP binds it directly (`source_address`); every **other** node must hop
through the owning node's SOCKS5 proxy (`socks5_proxy_server`). So the egress block that one node
emits differs from what another emits for the *same* IP.

**Consequence:** `rendered_policy(node) = f(shared_desired_state, node_identity)`. The shared desired
state is identical cluster-wide; the node identity (owned IPs + proxy role, listener binds, hostname,
spools) is local. A single blob installed verbatim everywhere would give every node the wrong
listeners and the wrong direct-vs-proxy egress.

---

## 3. The three propagation planes

| Plane | Example payload | Secret? | Consistency needed | Natural home |
|---|---|---|---|---|
| **① Shared desired state** | routing rules, egress pools, TLS policies, inbound rules, DKIM *signer definitions* (domain/selector/**path**), the egress-IP→owner map, the listener catalog | No | **Cluster-wide identical**, ordered by epoch | propagate (A/C below) |
| **② Node identity / topology** | this node's listener binds + `hostname` + spools, which egress IPs it owns, its proxy `host:port` | No | **Per-node**, stable, rarely changes | node-local config / a node registry |
| **③ Secret material** | **DKIM private keys**, SOCKS5/relay credentials | **Yes** | present on every node that needs it, **before** the policy referencing it goes live | provision from encrypted store, materialize locally |

The rendered policy per node = **render(① ⊕ ②)**, with ③'s files sitting at the paths ① names.

---

## 4. Plane ③ in detail — DKIM (and other secrets) must be replicated

The policy only ever carries `key = '{{ d.key_path }}'` — a **path**. For a node to DKIM-sign, the
**private key file must exist at that path on that node.** DKIM keys are secrets (AES-GCM encrypted
at rest, in Postgres like other iris-rs secrets). The requirements:

1. **Generate once, centrally.** A DKIM key for `(domain, selector)` is generated a single time (on
   the leader when the signer is created) and stored **encrypted**. If each node generated its own,
   the signatures would not verify against the one public key published in DNS. "Replicating DKIM" =
   making that **one** private key available on every signing node.
2. **Materialize locally, never on the wire in clear.** Each node, when it adopts desired-state epoch
   E, reads the encrypted key from the store, **decrypts locally** (node key from env/secret
   manager), and writes the key file at `key_path` with `0600`. Plaintext key bytes **never** enter
   the Raft log, Valkey, or any inter-node payload (consistent with the no-secrets-in-log invariant
   and Constitution VIII).
3. **Ordering.** The key file must land on a node **before** the policy that references its selector
   goes live, or signing fails. Rotations (new selector) are therefore two-step: provision the new
   key on every node, *then* activate the policy that uses it.
4. **DNS is separate and shared.** The matching public key lives in one DNS TXT record per
   domain/selector — external, published once, not a per-node artifact.

Same pattern covers SOCKS5 proxy auth (RFC1929) and SMTP relay creds if/when introduced: ref in the
policy, secret resolved per node from the encrypted store.

**Alternative (replicate encrypted key bytes through Raft/Valkey) — not recommended:** even
encrypted, it puts key material into the consensus log/cache, grows the store, and complicates
rotation/compaction; the encrypted store + local materialize achieves the same with the secret
staying off the shared substrate.

---

## 5. Constraints any solution must respect

1. **Deterministic, single-source render (Constitution V).** Rendering is deterministic given
   `(desired-state snapshot, node identity)`. Two models satisfy this (§6): the **leader renders a
   per-node policy for each node**, or **each node renders locally** from the shared snapshot + its
   own identity. Either way a node never *re-derives* the shared intent differently — it installs the
   shared snapshot as given. The cross-node risk shifts to **template/binary version skew** during
   rolling upgrades (mitigate: stamp a policy-format version into the epoch; a node refuses to render
   a snapshot that needs a newer template than it runs).
2. **Mail plane stays Postgres-independent (FR-002/003, D6).** kumod keeps delivering from the
   already-applied on-disk policy during any outage. Propagating a *new* change may depend on
   Postgres (§7); serving the *existing* one must not.
3. **Single-node default unchanged (D8).** With clustering off, the leader is the only node;
   everything below degenerates to exactly today's behaviour, zero overhead.
4. **Fencing extends to install.** A node adopts snapshot epoch E only if E ≥ its last applied epoch
   — symmetric with the apply CAS; a stale leader cannot regress a node.
5. **No secrets in the Raft log or any plaintext cross-node channel** (D7).
6. **Rolling, not simultaneous.** An `init_checksum` (listener) change restarts kumod — stagger
   across nodes, health-checked between, so mail flow never dips cluster-wide at once.
7. **Self-healing bootstrap.** A rejoining/new node converges to the current epoch (and has its
   plane-③ secrets materialized) before it reports healthy.

---

## 6. Two architectures for plane ①+② rendering

### Architecture X — propagate the shared snapshot; each node renders locally *(recommended)*

Propagate plane ① (the desired-state snapshot, checksummed + epoch'd). Each node renders its **own**
policy from that snapshot ⊕ its **own** plane-② identity, materializes plane-③ secrets, installs,
reloads/restarts.

- **Pros:** node-local facts (listeners, owned IPs) stay where they belong — a node already knows its
  own network identity; the leader need not maintain a registry of every node's interfaces. The
  thing that must be consistent (shared intent) is exactly the thing that propagates. Clean match to
  the egress model (each node decides direct-vs-proxy *relative to itself*). Self-healing.
- **Cons:** every node runs the renderer → requires template/version discipline (Constraint 1
  mitigation). Rendered-policy checksums differ per node, so health compares **"adopted snapshot
  epoch E"**, not a single rendered checksum.

### Architecture Y — leader renders one tailored policy per node

The leader holds a registry of every node's identity/topology, renders N node-specific policies, and
ships each node its own **verbatim** blob.

- **Pros:** strict single-renderer (no version-skew risk — only the leader's template matters).
- **Cons:** the leader must know every node's listener binds + owned IPs + proxy role — a per-node
  facts registry it must be fed (node registration) and re-render on every membership change;
  `config_state` becomes per-node rather than a singleton; the leader becomes renderer-for-all.
  Awkward: the leader ends up owning facts (a node's NICs) that are really the node's own.

**Verdict:** **X.** Node identity is genuinely node-local; X keeps the shared/local split honest and
is simpler to operate. Y's only advantage (one renderer) is better served by version-stamping the
snapshot than by centralizing node facts.

---

## 7. Transport for plane ① (given Architecture X)

Now the thing being moved is the **shared snapshot** (small structured data: rules, pools, signer
defs, the IP-owner map, listener catalog) — *not* rendered bytes.

Given the maintainer decision (no config changes while Postgres is offline), **Postgres is the single
source of truth** and the choice is settled — **Option A2**:

| Option | Role under the decision | Verdict |
|---|---|---|
| **A2** — nodes reconcile the shared snapshot from `config_state` (PG), epoch-checked, + a prompt "kick" | PG is the source of truth, which is exactly what the decision makes it | **recommended** |
| C — Raft commits `{epoch, checksum}`; snapshot bytes from a Valkey side store | only buys outage-time propagation, which is now **out of scope** | not needed |
| B — whole snapshot in the Raft log | ditto, plus log bloat | not needed |
| D — leader pushes to each node directly | rebuilds Raft; not self-healing | rejected |

"Prompt kick" = Valkey pub/sub or piggyback the Raft epoch commit, so nodes converge in seconds
rather than on a poll interval. (Valkey pub/sub is simplest and fits the stack; a missed kick is
harmless because the periodic reconcile is the backstop.)

**Why the decision is coherent.** The HA contract requires *already-applied* config to keep
delivering (on-disk policy — already satisfied) and events to buffer through a PG outage (done). It
does **not** require applying *new* config mid-outage. Making that explicit removes the only reason
to decouple propagation from PG, so the extra machinery of C/B is pure cost we now skip.

---

## 8. Recommendation

1. **Data-model prerequisite (do this first).** Give the model a notion of **node identity /
   node-scoped config** so the render can be parameterized. Authority model (see §8a): each node is
   the source of truth for *what it is*; the leader is the source of truth for *what the cluster
   should do*.
   - a **Node** entity (name, status, the egress IPs it owns, its proxy `host:port`, its listener
     binds + `hostname` + spools), feeding plane ②;
   - the egress model gains an **owner node** per IP so `get_egress_source` can render
     **node-relative** (own IP → `source_address`; else → `socks5_proxy_server` of the owner), per
     `docs/cluster-egress-kumo-proxy.md`;
   - **listeners move from the shared snapshot to node-scoped** (`l.bind`/`l.port`/`hostname` are
     per-node);
   - stamp a **policy-format version** into the applied epoch.
   Without this, propagation has nothing coherent to carry.

2. **Architecture X + Option A2 (the design).** `config_state` (PG) holds the shared desired-state
   snapshot + epoch and is the single source of truth. The apply becomes a *publish*, and every node
   — **the leader included** — converges by reconciling:

   **Apply (leader only, fenced):**
   1. Render + lint-gate; epoch CAS on `config_state.epoch` (fencing, as today).
   2. **Write the shared snapshot + epoch to `config_state` (PG). If PG is unreachable, refuse the
      whole apply here — return a clear 503/dependency error and touch no kumod.** *(This reorders
      today's flow, which writes the local kumod before recording PG; see the fix below.)*
   3. Kick (Valkey pub/sub).

   **Reconcile (every node, including the leader):**
   4. On kick or periodic tick, read `config_state`; if its epoch > my adopted epoch, adopt it
      (epoch-checked), **materialize plane-③ secrets locally** (§4), render my **own** policy from
      snapshot ⊕ my plane-② identity, install, reload/restart **rolling** (§5.6), record my adopted
      epoch for `/cluster/status`.

   This unifies the path (the leader is just node 0 of the reconcile), is self-healing for
   rejoin/add, and keeps the Raft log tiny and secret-free.

3. **Fix the apply ordering bug.** Today `PolicyService::apply` calls `self.mta.apply_config(...)`
   (writes/reloads the local kumod) **before** `self.state.set(...)` (records PG). Under the decision
   that is unsafe: a PG-down apply would advance the leader's kumod while no node can learn of it.
   Make the `config_state` write a **precondition** that gates the kumod install (step 2 before any
   kumod mutation). In the clustered path the leader shouldn't install to kumod inline at all — it
   publishes, then reconciles like every other node.

4. **Secrets (plane ③) always follow §4** — generate once centrally, store encrypted (PG),
   materialize per node, ordered before the referencing policy activates. Never through a log/cache in
   clear. **Options B/C** are unnecessary under the decision; **Option D** is rejected.

---

## 8a. Plane ② — how a node learns its identity (recommended model)

**Self-declared in local config, self-registered to a leader-owned `Node` registry, published as
shared state.** Authority split:

- **Authority = the node's local config.** Bind addresses, `hostname`/EHLO, spool paths, the egress
  IPs the node owns, and its proxy `host:port` are facts *about that machine* → they live in that
  node's deployment config (env/file), not hand-typed centrally. Listeners move here from the shared
  snapshot.
- **Single writer = the leader.** On startup a node **proposes** its declared identity; the leader
  validates and persists it to the `Node` table (keeps the single-writer invariant; the natural place
  to reject conflicts — e.g. two nodes claiming the same egress IP → surfaced in `/cluster/status`,
  never silently rendered into bad policy).
- **Visibility = shared state.** The `Node` registry is part of the snapshot every node reads —
  **required** so node B can render node-relative egress (it must know node A owns IP X and proxies
  at A's `host:port`). Same data powers the Cluster Health page.
- **Operator controls intent, not facts.** Pool membership, routing, TLS stay plane ① (operator-
  edited). Egress-IP **ownership** (which node has the IP) is a self-declared fact; which **pool** an
  IP serves is operator intent — keep them separate so a node re-registering its IPs cannot rewrite
  pool membership.

Mental model: *each node is the source of truth for what it is; the leader is the source of truth for
what the cluster should do; Postgres holds both and every node reconciles from it.* No new trust
mechanism — reuses leader-single-writer + Raft membership.

---

## 9. Validation (e2e-cluster harness additions)

New scenario `v5_config_propagation.sh` against the live 3-node cluster:

1. **Shared-intent propagation.** Apply a routing/pool change on the leader → assert all three nodes
   route the new way and `/cluster/status` shows every node adopted the new epoch.
2. **Per-node correctness.** Assert each node's **listeners** bind its own address/`hostname` (not the
   leader's) after adopting the same snapshot — i.e. node-parameterized render is correct.
3. **Cross-node egress.** With a real `proxy-server` + two egress IPs, assert a message injected on
   node A egresses via node B's IP (node A proxies; node B binds directly) — the node-relative
   direct-vs-proxy decision.
4. **DKIM replication (plane ③).** Add a signer → assert each node materializes the key file at
   `key_path` and signs with a signature that verifies against the one DNS public key; grep the Raft
   log, Valkey, and inter-node payloads to assert the **private key never appears** anywhere on the
   wire or in a log.
5. **Rolling restart.** Apply a listener change (`init_checksum` flips) → assert nodes restart
   **rolling**, not all at once; no cluster-wide mail-flow gap.
6. **Rejoin convergence.** Kill a node, apply a change, bring it back → it converges to the current
   epoch and materializes any new secrets without manual action.
7. **PG-outage refusal (the decision).** Stop Postgres, attempt a config apply → assert it is
   **refused with a clear dependency error and no kumod is touched** on any node, while mail keeps
   flowing from the already-applied on-disk policy. Restore PG → the same apply now succeeds and
   propagates.

---

## 10. Open questions for the maintainer

1. ~~Is propagation-during-Postgres-outage in scope?~~ **Resolved: No** (maintainer decision,
   2026-12-22). Config changes are disallowed while PG is offline → Option A2, no Option C.
2. ~~Where does node identity (plane ②) live?~~ **Resolved (recommended, §8a): self-declared in the
   node's local config → self-registered to a leader-owned `Node` registry → published as shared
   state.** Egress-IP ownership is a self-declared fact; pool membership stays operator intent.
3. **Prompt-kick transport:** Valkey pub/sub vs. riding the Raft epoch commit.
4. **Rollout sequencing:** leader-orchestrated rolling restart vs. per-node jittered self-application.
