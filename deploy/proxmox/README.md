# Proxmox install scripts

Create Ubuntu 24.04 VMs on a Proxmox VE 8+ host that run the **iris-rs** KumoMTA
control plane — either a single all-in-one node or an N-node cluster. The flow
follows the [Proxmox VE Helper-Scripts](https://github.com/community-scripts/ProxmoxVE)
style but stands alone: no remote library, no telemetry.

| Script | Runs on | Does |
|--------|---------|------|
| `iris-vm.sh` | the Proxmox **host**, as root | Creates the VM(s), wires the networks, injects a cloud-init snippet that runs the guest installer, and waits for it. |
| `install-guest.sh` | **inside** a fresh Ubuntu 24.04 VM, as root | Installs iris (from the released `.deb`), and — on the datastore node — PostgreSQL/TimescaleDB and Valkey (Redis). Idempotent; safe to re-run. |

## Quick start

On the Proxmox host, as root:

```sh
bash -c "$(curl -fsSL https://raw.githubusercontent.com/menta2k/iris-rs/HEAD/deploy/proxmox/iris-vm.sh)"
```

or from a checkout: `deploy/proxmox/iris-vm.sh` (add `--dry-run` to print the
`qm`/`pvesm` commands without creating anything). It asks a few questions
(topology, networks, SSH key, first-owner email), then builds everything. At the
end it prints the web-UI URL and how to read the generated admin password.

## Topologies

### Single node

iris + PostgreSQL/TimescaleDB + Valkey all on one box; the REST API / web UI is
on `:8080`. Postgres and Redis listen on localhost only. A public MTA interface
is optional (see *Networking*).

### Cluster (N nodes)

- **Node 1** runs the shared PostgreSQL/TimescaleDB + Valkey **and** iris.
- **Nodes 2..N** run iris only, pointing at node 1's database and Redis.
- Every node joins a **static-membership Raft group** for leader election and
  config fencing; Postgres is the single source of truth for desired state and
  each node reconciles from it (Raft carries only epoch/checksum metadata).

Private node addresses are assigned sequentially from the first node's address
you give (e.g. `10.0.10.11`, `.12`, `.13`).

> **Node 1 is the datastore single point of failure.** The iris nodes are HA
> (Raft quorum survives a node loss), but the shared Postgres/Redis on node 1 is
> not replicated by this installer. For a production datastore, run Postgres/Redis
> HA separately and point every node at it (see *External datastore* below).

Use an **odd** node count (3 or 5) so the Raft group has a clean quorum.

## Networking

- **Private network** (`MGMT_*`), always present: carries SSH, the web UI/API
  (`:8080`) and — in a cluster — node-to-node Raft RPC (`:7000`) plus the shared
  Postgres/Redis traffic to node 1. Management and cluster traffic share this one
  subnet.
- **Public network** (`PUBLIC_*`), optional (`PUBLIC_NET=yes`): a second,
  internet-facing NIC per node that holds the node's public **MTA IP addresses**
  and the **default gateway**. Each node's public IPs are given as a list
  (`PUBLIC_IPS_1`, `PUBLIC_IPS_2`, … — comma-separated CIDRs). The guest's
  `iris-net.service` applies the extra IPs and, because the default route now
  lives on the public NIC, a **static route** so `ADMIN_NETS` reach SSH/API over
  the private NIC via `MGMT_GW` (skipped for admin nets already on the private
  subnet). Without a public network the private NIC holds the default gateway.

## Disks

Each node has a system disk (`SYSTEM_GB`) and an optional data disk mounted at
`/var/lib/iris`. On the **datastore node** the Postgres and Valkey data
directories are moved onto that disk (bind-mounted back to their usual paths), so
give it the larger disk: **`DB_DATA_GB`** for the datastore node (node 1, or the
single node) and **`DATA_GB`** for each app node. `0` keeps state on the system
disk.

## Security model

- Inter-node Raft RPC is authenticated with a shared HMAC secret
  (`IRIS_CLUSTER_SECRET`, ≥32 chars, generated once and identical on all nodes).
  On the trusted private cluster network the installer uses plaintext transport
  (`allow_insecure`) + HMAC, firewalled so only cluster peers reach `:7000` and
  the datastore ports — this matches iris's own design choice over per-node mTLS.
  To add TLS, terminate it with a reverse proxy in front of each node's `:7000`
  and set `https://` peer URLs.
- When a public network is configured, SSH + `:8080` are allowed only on the
  **private** NIC from `ADMIN_NETS`; the public NIC opens the MTA ports
  (`25`, `465`, `587`) — nothing listens on them until KumoMTA runs there.
- In a cluster, the private network may reach the Raft port and kumo-proxy (`5000`,
  which has no login) of every node.
- Secrets at rest use `IRIS_SECRET_KEY` (AES-256); the session HMAC is
  `IRIS_SESSION_SECRET`. Both are generated once and shared across the cluster so
  encrypted data and sessions are valid cluster-wide. All secrets live only in
  each VM at `/root/iris.env` (`0600`) and `/etc/iris/iris.env` (`0640 root:iris`);
  none are written into `/etc/iris/iris.yaml`.
- The nftables firewall allows SSH + `:8080` only from `ADMIN_NETS`.

## Administrative access via Cloudflare Tunnel

To publish the admin interface (`:8080`) through Cloudflare instead of an external
HAProxy — with `cloudflared` on each node, a Load Balancer that follows the Raft
leader (via the unauthenticated `/api/v1/cluster/leader-health` probe), and
Cloudflare Access in front — see [`cloudflare-tunnel.md`](./cloudflare-tunnel.md).
It covers the admin interface only; SSH and MTA traffic are untouched.

## Upgrading

To move an existing node or cluster to a newer release — new `.deb`, database
migrations, and the rolling restart order for a cluster — see
[`upgrading.md`](./upgrading.md).

## Control plane only

iris is the **control plane**: it stores configuration and renders the kumod Lua
policy. The installed node runs with `kumomta.stub = true` (no live MTA). To
send mail, install the package `kumomta`, then run `sudo iris kumomta install`; it also
turns the stub mode off. See
[kumomta-config.md](../../docs/kumomta-config.md#how-kumomta-gets-the-configuration).

## Unattended / scripted installs

Every prompt can be preset with an environment variable of the same name; with
`UNATTENDED=1` nothing is asked and a missing required value is an error. Example:

```sh
# 3-node cluster, one private net (mgmt + cluster) plus a public MTA net per node
UNATTENDED=1 MODE=cluster NODE_COUNT=3 \
  MGMT_BRIDGE=vmbr1 MGMT_CIDR=10.0.10.11/24 DNS=1.1.1.1 \
  ADMIN_NETS=10.0.10.0/24,192.0.2.0/24 \
  PUBLIC_NET=yes PUBLIC_BRIDGE=vmbr0 PUBLIC_GW=203.0.113.1 MGMT_GW=10.0.10.1 \
  PUBLIC_IPS_1=203.0.113.10/28,203.0.113.11/28 \
  PUBLIC_IPS_2=203.0.113.20/28 \
  PUBLIC_IPS_3=203.0.113.30/28 \
  DB_DATA_GB=200 DATA_GB=20 \
  SSH_KEY_FILE=/root/.ssh/id_ed25519.pub ADMIN_EMAIL=admin@example.com \
  ./iris-vm.sh
```

Without a public network, drop the `PUBLIC_*`/`PUBLIC_IPS_*` variables and set
`MGMT_GW` as the default route on the private NIC.

## Running the guest installer by hand

On a fresh Ubuntu 24.04 VM you provisioned yourself, write `/root/iris.env` (see
the comment block at the top of `install-guest.sh` for the fields) and run it as
root:

```sh
./install-guest.sh            # all steps
./install-guest.sh iris config   # re-run only some steps
```

Steps: `base network disk postgres redis iris config firewall bootstrap`. Missing secrets
(`DB_PW`, `IRIS_SECRET_KEY`, `IRIS_SESSION_SECRET`, `BOOTSTRAP_ADMIN_PASSWORD`,
and `IRIS_CLUSTER_SECRET` in cluster mode) are generated into the env file on
first run, so a minimal single-node file needs only the non-secret settings.

### External datastore

To point iris at an existing Postgres/Redis instead of hosting it on node 1, set
`ROLE=app` on every node and provide `DB_HOST`, `DB_PW`, and `REDIS_HOST`
(+ `REDIS_PW`) pointing at your managed datastore; the `postgres`/`redis` steps
then no-op. (The `iris-vm.sh` host script always hosts the datastore on node 1;
use the guest installer directly for an external datastore.)

## What the guest installs

- `iris` from `https://github.com/menta2k/iris-rs/releases` (version pinned by
  `IRIS_VERSION`, checksum-verified when `IRIS_DEB_SHA256` is set), as a systemd
  service with an `EnvironmentFile` drop-in.
- On the datastore node: PostgreSQL 16 + TimescaleDB (Timescale's own build, for
  the event-log hypertables) and Valkey — with their data directories on the data
  disk when one is present.
- `/etc/iris/iris.yaml` (non-secret config) and `/etc/iris/iris.env` (secrets,
  connection strings, cluster settings).
- An nftables firewall.
