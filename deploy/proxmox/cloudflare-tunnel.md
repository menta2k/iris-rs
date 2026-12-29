# Admin access via Cloudflare Tunnel (replacing HAProxy)

This how-to exposes the **iris administrative interface** (the REST API / web UI
on `:8080`) through **Cloudflare Tunnel + Load Balancer + Access**, replacing an
external HAProxy that fronted the admin UI and routed it to the cluster leader.

**Scope: administrative interface only.** SSH and the public **MTA** traffic
(ports 25/465/587 on the public NIC) are *not* tunneled and are unchanged. Only
`:8080` is published, and only through Cloudflare.

It targets the cluster built by [`iris-vm.sh`](./iris-vm.sh): each node runs iris
on `:8080`, and exactly one node is the Raft **leader** at a time. Config writes
(e.g. applying config) are leader-only — a follower answers `409` with a leader
hint — so, like HAProxy before it, the admin URL must always land on the leader.

## How leader routing works

iris exposes an **unauthenticated, leader-only** health probe, built for exactly
this (`crates/iris-api/src/handlers/cluster.rs`):

```
GET /api/v1/cluster/leader-health
  → 200 Service ... on the quorum leader
  → 503 on a follower/learner, or when leadership is unknown
```

It reveals only whether this node is the leader — no data, no auth needed. A
Cloudflare Load Balancer **health monitor** probes it on every node; only the
leader is "healthy", so the Load Balancer sends all admin traffic to the leader
and re-routes automatically on failover. This is the same contract HAProxy used.

```
          ┌─────────────────── Cloudflare ───────────────────┐
  admin   │  Access (SSO/IdP)   Load Balancer admin.<domain>  │
  ───────▶│  gate the hostname   │  monitor: GET .../leader-health → expect 200
          │                      │                            │
          │        ┌─────────────┼─────────────┐              │
          └────────┼─────────────┼─────────────┼──────────────┘
                   │             │             │   (outbound 443 from each node;
             cfd tunnel    cfd tunnel    cfd tunnel  no inbound ports opened)
               node 1        node 2        node 3
            localhost:8080 localhost:8080 localhost:8080
            (leader → 200) (follower→503) (follower→503)
                   └───────── only the leader is "healthy" ──────┘
```

Because `cloudflared` dials **out** to Cloudflare (TCP 443) and reaches iris over
**loopback** (`localhost:8080`), no inbound firewall ports are opened on any node
and the nftables ruleset from the installer is unchanged. (The node already has
outbound internet via its default gateway.)

## Prerequisites

- A domain on Cloudflare (this guide uses `example.com`; the admin URL will be
  `admin.example.com`).
- **Cloudflare Zero Trust** enabled on the account (Tunnel + Access; the free
  tier covers a small team).
- **Cloudflare Load Balancing** — a **paid add-on**. It is what gives leader-only,
  health-checked routing; confirm current pricing for your account.
- An identity provider for Access (one-time-PIN email works out of the box; SSO
  is better).
- `sudo`/root on each iris node.

## Step 1 — run `cloudflared` on every node (remotely-managed token)

Create **one tunnel per node** in the dashboard — remotely-managed, so routes and
config live in Cloudflare and each node only needs its token.

1. Zero Trust → **Networks → Tunnels → Create a tunnel** → **Cloudflared**.
   Create one per node: `iris-1`, `iris-2`, `iris-3`. Copy each tunnel's **token**
   and note its **UUID** (shown on the tunnel's page).
2. For each tunnel, add a **Public Hostname** so `cloudflared` forwards that host
   to iris. Use a *distinct* name per node (the Load Balancer ties them together
   later):
   - **Subdomain/Hostname**: `n1.iris-admin` · **Domain**: `example.com`
     → `n1.iris-admin.example.com` (then `n2…`, `n3…`)
   - **Service**: **HTTP** `localhost:8080`  ← HTTP, not HTTPS; iris `:8080` is
     plain HTTP and the hop is loopback.
3. On each node, install `cloudflared` and register the service with that node's
   token (Ubuntu 24.04 "noble"):

   ```sh
   sudo mkdir -p --mode=0755 /usr/share/keyrings
   curl -fsSL https://pkg.cloudflare.com/cloudflare-main.gpg \
     | sudo tee /usr/share/keyrings/cloudflare-main.gpg >/dev/null
   echo "deb [signed-by=/usr/share/keyrings/cloudflare-main.gpg] https://pkg.cloudflare.com/cloudflared noble main" \
     | sudo tee /etc/apt/sources.list.d/cloudflared.list
   sudo apt-get update && sudo apt-get install -y cloudflared

   # one node = one token (keep the token secret; it grants the tunnel)
   sudo cloudflared service install <THIS_NODE_TUNNEL_TOKEN>
   systemctl status cloudflared --no-pager
   ```

   The tunnel page should show the connector **HEALTHY**.

> The token is a credential. Treat it like the other node secrets (do not commit
> it; store it only on the node / in your secret manager). It is not written by
> the iris installer.

## Step 2 — Load Balancer that follows the leader

Create a **public** Load Balancer whose pool has one endpoint per node, pointed at
each node's tunnel, with a health monitor on the leader probe.

Dashboard → **Load Balancing → Create load balancer → Public load balancer**:

1. **Select website**: `example.com`. **Hostname**: `admin.example.com` (this is
   the one admin URL your team uses).
2. **Create a pool** (e.g. `iris-admin`). Add **one endpoint per node** — a pool
   endpoint points at a tunnel by its UUID, and **a pool cannot reference the same
   tunnel UUID twice**, so each node needs its own tunnel (Step 1):

   | Endpoint name | Endpoint address | Header value (Host) | Weight |
   |---------------|------------------|---------------------|--------|
   | iris-1 | `<UUID_1>.cfargotunnel.com` | `n1.iris-admin.example.com` | 1 |
   | iris-2 | `<UUID_2>.cfargotunnel.com` | `n2.iris-admin.example.com` | 1 |
   | iris-3 | `<UUID_3>.cfargotunnel.com` | `n3.iris-admin.example.com` | 1 |

   The **Header value** is the per-endpoint `Host` override `cloudflared` matches
   against its Public Hostname rule from Step 1.
3. Attach a **Monitor** (TCP monitors are not supported for tunnel endpoints — use
   HTTPS):
   - **Type**: HTTPS · **Port**: `443` · **Method**: `GET`
   - **Path**: `/api/v1/cluster/leader-health`
   - **Expected code(s)**: `200`
   - **Interval** ~`10s`, **Retries** `2`, **Timeout** `5s`
   - Leave the monitor `Host` empty so each endpoint's own **Header value** is
     used when probing it.

   Only the leader returns `200`, so only its endpoint is healthy. The body is the plain text
   `YES` on the leader and `NO` on the others.
4. **Steering**: leave at the default (off / failover). With a single healthy
   endpoint at a time, all traffic goes to the leader. Set the pool as its own
   fallback.
5. Save & deploy. Cloudflare manages the `admin.example.com` DNS record as the
   Load Balancer (proxied).

During a leader election there is a brief window where every endpoint is `503`
(no leader) and the Load Balancer has no healthy origin — the same transient
HAProxy would see. It clears as soon as a new leader is elected.

## Step 3 — gate access with Cloudflare Access

Put **Access** in front so only your identities reach the iris login page
(defense in depth over iris's own login/MFA/RBAC).

1. Zero Trust → **Access → Applications → Add a self-hosted application**:
   - **Application domain**: `admin.example.com` (the Load Balancer hostname).
   - **Policy**: Allow your IdP group / email domain (or OTP email to start).
2. Protect the per-node hostnames too, so they cannot be reached directly,
   bypassing the leader routing. Add a self-hosted application for
   `*.iris-admin.example.com` with the **same** allow policy.
3. **Let the health monitor through.** Cloudflare Load Balancer monitors cannot
   present an Access login, so the leader-health path must not require Access. Add
   a **path-scoped** self-hosted application that is evaluated first:
   - **Application domain** (with path): `*.iris-admin.example.com` +
     **Path**: `/api/v1/cluster/leader-health`
   - **Policy**: a single **Bypass** rule (Everyone).

   This is safe: the probe is unauthenticated by design and discloses only whether
   the node is the leader. (Alternatively, keep the whole hostname behind Access
   and attach an Access **service token** to the monitor via its custom request
   headers `CF-Access-Client-Id` / `CF-Access-Client-Secret` — confirm the exact
   fields against your Access configuration.)

Admins now browse to **`https://admin.example.com`**, authenticate at Access, and
land on the iris login of the current leader.

## Step 4 — retire HAProxy / tighten the node firewall (optional)

- Point your admin DNS / bookmarks at `admin.example.com` and decommission the
  HAProxy VIP that used to front `:8080`.
- Since admins now arrive via the tunnel (loopback on each node), you can narrow
  the installer's `ADMIN_NETS` so `:8080` is reachable on the private NIC only
  from a small jump range (or not at all), without losing admin access. SSH stays
  as configured. See [`README.md`](./README.md) (Networking / Security model).

## Verify

```sh
# On each node: iris answers locally, and the leader probe reflects leadership.
curl -fsS -o /dev/null -w '%{http_code}\n' http://localhost:8080/api/v1/cluster/leader-health
#   → 200 on exactly one node (the leader), 503 on the others

# From your laptop (after Access login in a browser): the admin URL resolves to
# the leader. Force a failover and watch it follow:
#   on the current leader:  sudo systemctl stop iris
#   within ~10–20s a new leader is elected; admin.example.com re-routes to it.
#   restart it:            sudo systemctl start iris
```

In the dashboard, **Load Balancing → your LB → pool** shows exactly one endpoint
healthy at a time, flipping on failover.

## Notes & caveats

- **Admin interface only.** This does not tunnel SMTP/MTA traffic or SSH; those
  keep their own NICs and firewall rules.
- **Load Balancing is a paid Cloudflare add-on.** Tunnel and Access (small team)
  are free. The leader-only behavior depends on the Load Balancer health monitor.
- **Node-1 datastore SPOF is unchanged.** This only changes how the admin UI is
  reached; it does not make Postgres/Redis HA (see `README.md`).
- **`cloudflared` needs outbound TCP 443.** The installer opens no inbound ports
  for the tunnel; nothing in the nftables ruleset changes.
- The leader-health contract lives in `crates/iris-api/src/handlers/cluster.rs`
  and is route-mapped at `/api/v1/cluster/leader-health`
  (`crates/iris-api/src/lib.rs`).

## Sources

- [Cloudflare — Public load balancers (Tunnel)](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/routing-to-tunnel/public-load-balancers/)
- [Cloudflare — Private Network Load Balancing with Tunnels (LTM)](https://developers.cloudflare.com/load-balancing/local-traffic-management/ltm-tunnels-setup/)
- [Cloudflare — Load Balancing monitors](https://developers.cloudflare.com/load-balancing/monitors/)
- [Cloudflare — Install cloudflared / remotely-managed tunnels](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/)
