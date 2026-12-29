# Deploying a 3-node iris-rs cluster on bare metal

This is a step-by-step runbook for standing up a **3-node high-availability
cluster** of the iris-rs KumoMTA control plane on bare-metal (or VM) hosts,
without Docker. It is the production counterpart to the Docker harness in
`tests/e2e-cluster/`.

Read [clustering.md](./clustering.md) first for the HA model (Raft leadership,
fenced apply, Postgres-independent data plane, durable event buffer, config
propagation). This guide is the *how-to-install*; that doc is the *how-it-works*.

> **Single-node?** You don't need any of this. Install the package, set the three
> secrets in Step 5, leave every `IRIS_CLUSTER_*` variable unset, and start the
> service. Everything below is the opt-in cluster path.

---

## 1. Architecture & what runs where

Each of the three nodes runs the **same three processes**:

| Process | Role | Listens on |
|---|---|---|
| `iris` | control plane (REST API + reconcile worker + Raft member) | `:8080` HTTP (API), `:7000` Raft RPC (inter-node) |
| `kumod` | the MTA that actually sends mail; reads iris-rendered Lua policy | `:25` (inbound MX), `:587`/`:2525` (authenticated submission), egress |
| Valkey | member of the clustered event buffer + suppression/injection cache | `:6379` (+ `:16379` cluster bus) |

Two more roles live **on the cluster, not on every node**:

| Role | Placement | Why |
|---|---|---|
| **PostgreSQL + TimescaleDB** | one node (e.g. `iris-1`), or a dedicated DB host | Single source of truth for config + event history. The cluster keeps **sending mail and buffering events while it is down** — it is not on the hot path. Replicated/HA Postgres (Patroni) is an optional, orthogonal add-on. |
| **Load balancer** (HAProxy) | a VIP in front of all three, or one per node | The control plane is single-writer: `apply` is leader-only. The LB health-checks the leader probe and routes API traffic to the current leader, re-routing automatically on failover. |

```
                         ┌─────────────── HAProxy (VIP :80/:443) ───────────────┐
                         │   httpchk GET /api/v1/cluster/leader-health → 200     │
                         │   (only the Raft leader answers 200; others 503)      │
                         └───────┬───────────────┬───────────────┬──────────────┘
                                 │ :8080         │ :8080         │ :8080
                      ┌──────────▼───┐ ┌─────────▼────┐ ┌────────▼─────┐
                      │   iris-1     │ │   iris-2     │ │   iris-3     │
                      │  iris :8080  │ │  iris :8080  │ │  iris :8080  │
                      │  raft :7000 ◄┼─┼─► raft :7000◄┼─┼─► raft :7000 │   openraft: elects
                      │  kumod       │ │  kumod       │ │  kumod       │   ONE leader, PG-independent
                      │  valkey ◄────┼─┼───► valkey ◄─┼─┼───► valkey   │   Valkey cluster: event buffer
                      │  PostgreSQL  │ │              │ │              │   PG on iris-1 only
                      └──────────────┘ └──────────────┘ └──────────────┘
```

The three Raft members elect a single leader over an HMAC-authenticated channel;
leadership does **not** depend on Postgres. Only the leader applies config;
followers (and the minority side of a partition) refuse writes with `409` — no
split-brain. See [clustering.md](./clustering.md).

---

## 2. Prerequisites

**Hosts** — 3 nodes. A reasonable production baseline per node: 4+ vCPU, 8+ GB
RAM, fast SSD for the Postgres node and for each Valkey member's append dir. A
recent Linux (Debian 12 / Ubuntu 22.04+ / RHEL 9+); the examples use `systemd`
and the `.deb`/`.rpm` package built from `deploy/nfpm/`.

**Stable identities** — pick a stable node id and a resolvable hostname for each:

| Node id | Hostname (example) | Runs PG? |
|---|---|---|
| `iris-1` | `iris-1.mail.example.com` | yes |
| `iris-2` | `iris-2.mail.example.com` | no |
| `iris-3` | `iris-3.mail.example.com` | no |

**Network / firewall** — open between the three nodes (and only between them for
the internal ports):

| Port | Proto | From → To | Purpose |
|---|---|---|---|
| `7000` | TCP | node ↔ node | Raft RPC (inter-node consensus) — **never expose publicly** |
| `6379`, `16379` | TCP | node ↔ node | Valkey client + cluster bus — **private only** |
| `5432` | TCP | each node → PG host | Postgres |
| `8080` | TCP | LB → node | iris REST API |
| `80`/`443` | TCP | operators → LB | control-plane UI/API via the LB |
| `25`, `587` | TCP | internet / clients → node | SMTP (kumod) |

**DNS/TLS** — plan this before launch; it governs deliverability, not just the
control plane. PTR/A/HELO per sending IP, SPF/DKIM/DMARC for your sending
domains, and MX for inbound. The **Tools → Self Test** page (spec 006) checks all
of this once you're up.

**Time** — run NTP on all three. Raft election timing and TOTP MFA both assume
reasonably synced clocks.

---

## 3. Install PostgreSQL + TimescaleDB (on `iris-1`)

Install PostgreSQL 15+ and the TimescaleDB extension (per TimescaleDB's own repo
instructions for your distro), then create the role and database:

```sql
CREATE ROLE iris WITH LOGIN PASSWORD '<strong-db-password>';
CREATE DATABASE iris OWNER iris;
\c iris
CREATE EXTENSION IF NOT EXISTS timescaledb;
```

Allow the other two nodes to reach it. In `postgresql.conf` set
`listen_addresses = '*'` (or the private NIC), and in `pg_hba.conf` restrict to
the cluster's private subnet with TLS, e.g.:

```
hostssl  iris  iris  10.0.0.0/24  scram-sha-256
```

**iris applies its own schema migrations on startup** (`migrate_on_start: true`
in the config, run by the first node to come up) — you do not run migrations by
hand. See `crates/iris-db/migrations/`.

> A second node can hold a copy that takes over when `iris-1` is lost: see
> [A standby copy of the database](standby-database.md). To turn a single node that is already
> in use into a cluster, see [From one node to a standby database](upgrade-single-node.md).

> Do **not** put the DB password on a command line. It lives in each node's
> `DATABASE_DSN` inside the `0600` env file in Step 5.

---

## 4. Install the Valkey cluster (all three nodes)

iris uses a **clustered** Valkey/Redis for the durable event buffer and the
write-through suppression/injection caches (`IRIS_REDIS_CLUSTER=true` expects a
cluster, not a standalone server). A Redis-protocol cluster needs at least 3
masters; for HA run **6 members — one master + one replica per host** (this is
what the e2e harness models), so losing a whole node keeps a quorum of masters.

On each node install Valkey (or Redis 7+) and run two instances bound to the
**private** interface, e.g. ports `6379` (master) and `6380` (replica), each with
`cluster-enabled yes`, `appendonly yes`, and a distinct `cluster-config-file`.
Then form the cluster once from any node:

```sh
valkey-cli --cluster create \
  iris-1:6379 iris-2:6379 iris-3:6379 \
  iris-1:6380 iris-2:6380 iris-3:6380 \
  --cluster-replicas 1
```

Verify: `valkey-cli -h iris-1 -p 6379 cluster info` shows `cluster_state:ok`.

> `IRIS_REDIS_ADDR` (step 7) needs `127.0.0.1` with the port of the master first, then the three
> masters: KumoMTA gets only the first address, the same on all nodes. So bind each instance to
> `127.0.0.1` too. The rest of the topology is found from the cluster. A cluster that is already
> in use with one Valkey: [From one Valkey to a cluster](valkey-cluster.md).

---

## 5. Install kumod (all three nodes)

Install the package `kumomta` on each node per KumoMTA's own docs. Iris does not ship it. It
generates the policy that KumoMTA loads, and restarts KumoMTA when listeners change.

A fresh KumoMTA loads only its own policy. Once Iris runs (step 8), connect the two **on each
node, one after the other**:

```sh
sudo iris kumomta install
```

This makes KumoMTA load the policy of Iris, and lets Iris write it and restart KumoMTA. What
exactly it changes, and how to go back, is in
[kumomta-config.md](./kumomta-config.md#how-kumomta-gets-the-configuration). Then check
**Dashboard → Services**.

If inbound mail is to be checked for spam, also install rspamd on each node and set
`IRIS_RSPAMD_STUB=false` and `IRIS_RSPAMD_BASE_URL` in step 7.

> **Egress & cross-node routing.** Each node owns its own egress IP(s); a message
> that must leave via another node's IP hops that owner's SOCKS5 proxy
> automatically. Once Iris runs, `sudo iris proxy install` sets that proxy up on each
> node: see [cluster-egress-kumo-proxy.md](./cluster-egress-kumo-proxy.md).

---

## 6. Install the iris package (all three nodes)

Build the `.deb`/`.rpm` from this repo and install it on each node:

```sh
cargo build --release --bin iris
IRIS_VERSION=0.1.0 nfpm package -f deploy/nfpm/nfpm.yaml -p deb -t dist/
# copy dist/iris_0.1.0_amd64.deb to each node, then:
sudo apt install ./iris_0.1.0_amd64.deb
```

The package (see `deploy/nfpm/`) installs:

- `/usr/bin/iris`
- `/etc/iris/iris.yaml` (config, `0640`, `noreplace` on upgrade)
- `/lib/systemd/system/iris.service` — runs as the unprivileged `iris` user, with
  `ProtectSystem=strict` and `ReadWritePaths=/var/lib/iris`. **The Raft data dir
  must be under `/var/lib/iris`** or the hardened unit can't write it.

---

## 7. Secrets & per-node environment

The systemd unit runs `iris --config /etc/iris/iris.yaml`. **Secrets must come
from the environment, not the YAML.** Add a drop-in that loads a root-owned,
`0600` env file, on every node:

```sh
sudo install -d -m 0750 -o iris -g iris /etc/iris
sudo tee /etc/systemd/system/iris.service.d/10-env.conf >/dev/null <<'EOF'
[Service]
EnvironmentFile=/etc/iris/iris.env
EOF
sudo chmod 0600 /etc/iris/iris.env && sudo chown root:iris /etc/iris/iris.env
```

### Cluster-wide secrets — identical on all three nodes

Generate once, then copy to each node's `/etc/iris/iris.env`:

```sh
openssl rand -hex 32    # IRIS_SECRET_KEY     (AES-256 key for secrets at rest — 64 hex chars)
openssl rand -hex 32    # IRIS_SESSION_SECRET (session-token signing key)
openssl rand -hex 32    # IRIS_CLUSTER_SECRET (>=32 chars; HMAC for inter-node Raft RPC)
```

- `IRIS_SECRET_KEY` **must be byte-identical on all nodes** — it decrypts DKIM
  private keys and other at-rest secrets that every node materializes locally
  (`0600`). A mismatch means a node can't decrypt what the leader stored.
- `IRIS_CLUSTER_SECRET` **must match on all nodes** — it authenticates Raft RPC.
- Store these in a secret manager and render the env file at deploy time. **Never
  commit them or put them in `iris.yaml`.** Rotating `IRIS_SECRET_KEY` requires
  re-encrypting stored secrets — plan it as a maintenance operation.

### Per-node env file — only `NODE_ID` differs

`/etc/iris/iris.env` on **`iris-1`** (adjust `IRIS_CLUSTER_NODE_ID` per node):

```sh
# --- data plane (same on all nodes) ---
IRIS_DATABASE_DSN=postgres://iris:<strong-db-password>@iris-1.mail.example.com:5432/iris?sslmode=require
IRIS_REDIS_CLUSTER=true
IRIS_REDIS_ADDR=127.0.0.1:6379,iris-1:6379,iris-2:6379,iris-3:6379

# --- secrets (same on all nodes) ---
IRIS_SECRET_KEY=<64-hex from openssl>
IRIS_SESSION_SECRET=<hex from openssl>
IRIS_CLUSTER_SECRET=<hex from openssl, >=32 chars>

# --- cluster identity ---
IRIS_CLUSTER_ENABLED=true
IRIS_CLUSTER_NODE_ID=iris-1
IRIS_CLUSTER_PEERS=iris-1@iris-1.mail.example.com:7000,iris-2@iris-2.mail.example.com:7000,iris-3@iris-3.mail.example.com:7000
IRIS_CLUSTER_BIND=0.0.0.0:7000
IRIS_CLUSTER_DATA_DIR=/var/lib/iris/cluster

# --- per-node identity (optional; defaults derive from hostname) ---
# IRIS_NODE_HOSTNAME=iris-1.mail.example.com
# IRIS_NODE_OWNED_EGRESS_IPS=203.0.113.11        # distinct per node; the leader rejects collisions
# IRIS_NODE_PROXY_ENDPOINT=10.0.0.11:5000        # only for a proxy set up by hand; `iris proxy install` registers its own

# --- kumod wiring (real MTA, not the stub) ---
IRIS_KUMOMTA_STUB=false
IRIS_KUMOMTA_CONFIG_PATH=/opt/kumomta/etc/policy/iris_generated.lua
# Reload and restart: see `sudo iris kumomta install` in step 5.

# --- one-time: bootstrap the first owner on an empty DB (see Step 8) ---
IRIS_BOOTSTRAP_ADMIN_EMAIL=admin@example.com
IRIS_BOOTSTRAP_ADMIN_PASSWORD=<strong-initial-password>
```

Notes:

- `IRIS_CLUSTER_PEERS` lists **all three members including self**, as
  `id@host:port`, identical on every node. Only `IRIS_CLUSTER_NODE_ID` changes.
- `IRIS_CLUSTER_DATA_DIR` holds the Raft term/log in redb and **must survive
  restarts** — keep it on local disk under `/var/lib/iris`, never `/tmp`.
- **TLS between nodes:** peer URLs are `https://` and HMAC-authenticated by
  default. For a trusted private subnet you *may* set
  `IRIS_CLUSTER_ALLOW_INSECURE=true` to permit plaintext peer URLs — do this only
  on a genuinely isolated network; prefer real TLS otherwise.
- Any `IRIS_CLUSTER_*` / `IRIS_REDIS_*` value can also be set under the `cluster:`
  and `redis:` keys in `iris.yaml`; the env form shown here keeps secrets out of
  the config file and is preferred for the sensitive values.

---

## 8. First start, bootstrap, and leadership

Reload systemd and start the nodes:

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now iris     # on each of iris-1, iris-2, iris-3
```

The first node to reach Postgres runs the schema migrations. With
`IRIS_BOOTSTRAP_ADMIN_EMAIL`/`_PASSWORD` set, iris creates the first owner account
on an empty DB (`ensure_bootstrap_owner`, spec FR-009). **After the first
successful login and MFA enrollment, remove the two `IRIS_BOOTSTRAP_ADMIN_*`
lines** from the env files and `daemon-reload` — they are a one-shot seed.

Confirm exactly one leader emerged (unauthenticated probe — `200` on the leader,
`503` on followers):

```sh
for n in iris-1 iris-2 iris-3; do
  printf '%s → ' "$n"; curl -s -o /dev/null -w '%{http_code}\n' "http://$n:8080/api/v1/cluster/leader-health"
done
# exactly one 200, two 503
```

Each node **self-registers its identity** (listeners, hostname, spool paths,
owned egress IPs, proxy endpoint) with the leader on startup; the leader rejects
two nodes claiming the same egress IP. Check the full picture (needs a
`cluster:read` session token):

> **Seed-once (spec 008):** the `cluster.identity` block in each node's
> `iris.yaml` is used on the node's **first** registration only. Its listeners are
> added to **Outbound → Listeners** scoped to that node, and VMTAs that already use
> one of its owned egress IPs get it as their **Owner node**. From then on edit them
> there: a listener's **Scope** is "All nodes" or one node, and a VMTA's **Owner
> node** binds its IP while peers reach it through that node's kumo-proxy. These
> edits, and a newly joined node's seeded listeners, take effect on the next
> **Apply config**. A VMTA created later needs its Owner node set explicitly.
>
> Each node's **proxy endpoint** is set by `sudo iris proxy install` on that node, or on
> **Operations → Cluster Health**, and applies by itself on the next reconcile (~5s). `hostname` and spool paths stay
> config-driven.
>
> If a node's own listener and an "All nodes" listener would claim the same
> address and port, the node's own listener is used.

> **Upgrading from v0.3.0 or earlier:** use v0.4.1 or later, not v0.4.0, which does
> not carry over per-node listeners and egress IPs. Nodes keep their previous
> behavior until the first **Apply config** after the upgrade. Before that apply,
> review **Listeners**: entries there were ignored in cluster mode before and now
> default to "All nodes", so scope any that bind a node-specific IP.

```sh
curl -s http://iris-1:8080/api/v1/cluster/status | jq    # leader, term, quorum, per-node health + epoch
```

---

## 9. Put the load balancer in front

Route operator/API traffic to the current leader by health-checking the
leader-only probe. Minimal HAProxy (mirrors `tests/e2e-cluster/haproxy.cfg`):

```haproxy
frontend fe
  bind *:80
  # terminate TLS here in production: bind *:443 ssl crt /etc/haproxy/iris.pem
  default_backend iris_nodes

backend iris_nodes
  option httpchk GET /api/v1/cluster/leader-health
  http-check expect status 200
  default-server check inter 2s fall 2 rise 1
  server iris-1 iris-1.mail.example.com:8080
  server iris-2 iris-2.mail.example.com:8080
  server iris-3 iris-3.mail.example.com:8080
```

Only the leader answers `200` (with the text `YES`; the others `503` and `NO`), so only it is marked UP; on failover the old
leader starts returning `503` and the new one `200`, and HAProxy re-routes within
a couple of check intervals. Reads on the leader are fine — control-plane read
volume is tiny. Run HAProxy itself HA (keepalived VIP, or one instance per node)
so the LB isn't a new single point of failure.

> SMTP traffic (ports 25/587) goes **directly to the nodes' kumod**, not through
> this control-plane LB. Balance inbound MX via DNS MX records across the nodes;
> submission clients connect to a node or a separate submission VIP.

If a load balancer distributes SMTP, let it ask Iris on each node whether the node takes
mail. `GET /health/traffic` needs no login and answers `200`, or `503` during maintenance
and when KumoMTA does not answer:

```haproxy
backend submission
  mode tcp
  option httpchk GET /health/traffic
  http-check expect status 200
  default-server check port 8080 inter 5s fall 2 rise 2
  server iris-1 iris-1.mail.example.com:587
  server iris-2 iris-2.mail.example.com:587
  server iris-3 iris-3.mail.example.com:587
```

---

## 10. Verify the HA behavior

Confirm the guarantees before going live (bare-metal equivalents of the harness
scenarios in `tests/e2e-cluster/`):

1. **Leadership** — one `200`, two `503` (Step 8).
2. **Leader failover** — stop `iris` on the leader; within a few seconds another
   node answers `200` and the LB re-routes. Restart it; it rejoins as a follower.
3. **Postgres outage** — stop Postgres. Mail acceptance/sending and event
   buffering continue; `GET /api/v1/cluster/buffer` shows the backlog growing.
   **Config `apply` is refused with `503`** while PG is down (nothing is
   mutated). Bring PG back: buffered events drain and persist **exactly once**
   (idempotent on `kumo_id`/`report_id`/`message_id`).
4. **Valkey member loss** — kill one node's Valkey master; its replica is promoted
   and the cache/buffer stay available.

---

## 11. Day-2 operations

- **Config apply is a publish.** In cluster mode, `POST /kumo-config/apply` on the
  leader renders, lint-gates, commits a monotonic epoch (= Raft term), and writes
  the shared snapshot to Postgres `config_state` → `{"status":"published",
  "epoch":N}`. Every node then converges via its reconcile loop (on a Valkey
  "kick" or a periodic tick): reload for content-only changes, a **health-checked
  one-node-at-a-time restart** for listener/init changes, halting the rollout if a
  node fails to come back healthy. You don't push to each node by hand.
- **Node by node.** On **KumoMTA Config**, choose *One node after the other* before you
  apply (this needs `cluster:write` too). A node has 5 minutes to install the configuration, then its KumoMTA must answer
  for the chosen time (30 seconds by default) before the next one starts. At the first
  problem it stops, and you decide: try the node again, continue without it, or cancel.
  A node that failed to install it gets its earlier policy back, and one you left out
  keeps what it has until the next Apply. The page names the nodes that do not use the
  active configuration.
  After *Cancel* the nodes keep what they have until the next Apply; to go back, restore
  the earlier version under **Config History** and apply it. During a deployment no other
  Apply is possible. A node that is switched off must be in maintenance; it is skipped
  and gets the configuration when it is back.
- **Maintenance.** Before you switch a node off, start maintenance on **Cluster Health**
  (or `PUT /api/v1/cluster/nodes/{id}/maintenance`). KumoMTA then refuses new mail with
  `421 4.3.2` within about 15 seconds, without a restart, and sends what it has. When the
  page says *Empty*, switch it off; *Still accepts mail* means that the node has not
  taken this up yet. Mail that other servers refuse for now stays until it
  is delivered or expires; it is not moved to other nodes. Maintenance lasts until you end
  it, also across restarts. Mail given to KumoMTA's own HTTP API is not refused.
- **Adding/replacing a node.** Install the package + kumod + Valkey, add it to
  `IRIS_CLUSTER_PEERS` on **all** nodes (rolling `daemon-reload`/restart), give it
  the same secrets and a fresh `IRIS_CLUSTER_NODE_ID` + empty data dir; it joins,
  self-registers, and the next apply converges it. Scale the Valkey cluster with
  `valkey-cli --cluster add-node` + reshard.
- **Upgrades.** Roll one node at a time: start maintenance and wait until it is empty (the
  control-plane LB avoids a stopped node by itself). Upgrade the package, restart, wait for it to
  rejoin healthy in `/cluster/status`, end maintenance, then move on. Apply DB-schema-affecting
  releases on a node that can reach PG (migrations run on start).
- **Backups.** Back up Postgres (`pg_dump`/WAL archiving) — it holds config +
  history. The Raft data dirs and Valkey AOF are rebuildable cluster state, not
  primary backups. DKIM private keys live encrypted in PG (decrypted only to
  `0600` files locally), so a PG backup + the `IRIS_SECRET_KEY` restores them.
- **Observability.** `GET /api/v1/cluster/status` (leader/term/quorum, per-node
  adopted epoch + checksum, `in_sync`/`catching_up`/`incompatible`/`conflict`,
  rollout view) and `GET /api/v1/cluster/buffer` (event-sync backlog). The UI's
  **Cluster Health** page (Operations) surfaces both.

---

## 12. Security checklist

- [ ] `IRIS_SECRET_KEY`, `IRIS_SESSION_SECRET`, `IRIS_CLUSTER_SECRET` generated
      with a CSPRNG, identical where required, stored in a secret manager, never
      in `iris.yaml` or git. Env file is `0600`.
- [ ] Raft (`7000`) and Valkey (`6379`/`16379`) reachable **only** between the
      three nodes (firewall / private VLAN) — never from the internet.
- [ ] Real TLS between nodes (peer URLs `https://`); `IRIS_CLUSTER_ALLOW_INSECURE`
      left unset unless on a truly isolated subnet.
- [ ] Postgres requires TLS (`sslmode=require`) and `scram-sha-256`, scoped to the
      cluster subnet in `pg_hba.conf`.
- [ ] Control-plane LB terminates TLS (`:443`); `8080` not exposed publicly.
- [ ] Bootstrap-admin env vars removed after first login; MFA enrolled
      (`mfa_required: true`).
- [ ] kumod submission listeners require AUTH; set per-listener **Allowed From
      domains** (spec 007) to block sender-domain typos — see
      [kumomta-config.md](./kumomta-config.md).
- [ ] SPF/DKIM/DMARC/PTR verified via **Tools → Self Test** (spec 006).

---

## 13. Troubleshooting

| Symptom | Likely cause / fix |
|---|---|
| No node returns `200` on `leader-health` | No quorum. Check `7000` reachable between all three, `IRIS_CLUSTER_SECRET` identical, `IRIS_CLUSTER_PEERS` lists all members with the same ids, and clocks are synced. |
| Node won't start: can't write Raft dir | `IRIS_CLUSTER_DATA_DIR` must be under `/var/lib/iris` (the unit's `ReadWritePaths`). `chown iris:iris`. |
| `apply` returns `503` | Postgres unreachable — the `config_state` write is the precondition. Mail still flows; fix PG, retry. |
| `apply` returns `409` | You hit a follower. Send control-plane writes through the LB (leader-routed), not a node directly. |
| Follower stuck `catching_up` / `incompatible` in `/cluster/status` | Check its reconcile logs; verify `IRIS_SECRET_KEY` matches (DKIM decrypt) and its kumod reload/restart commands work. |
| Two nodes rejected for same egress IP | Each node must declare distinct owned egress IP(s). Fix the node's egress config and re-register (restart). |
| Events not persisting after PG recovery | Check Valkey cluster `cluster_state:ok` and that ingest workers are running; unacked stream entries redeliver automatically. |

---

### See also

- [clustering.md](./clustering.md) — HA model and guarantees
- [cluster-config-propagation-eval.md](./cluster-config-propagation-eval.md) — 3-plane propagation design
- [cluster-egress-kumo-proxy.md](./cluster-egress-kumo-proxy.md) — node-relative egress via SOCKS5
- [kumomta-config.md](./kumomta-config.md) — policy rendering, reload vs restart, submission guardrails
- `tests/e2e-cluster/` — the Docker harness this runbook mirrors
- `configs/iris.example.yaml` — every config key with inline docs
