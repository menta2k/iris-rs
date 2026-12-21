# Design sketch: cluster egress via kumo-proxy

**Status:** design sketch (future work, likely spec 003). Not implemented.
**Source:** https://docs.kumomta.com/userguide/operation/kumo-proxy/ +
`reference/kumo/make_egress_source/`.

## Problem

In a multi-node KumoMTA cluster, each node ideally sends from the **same pool of
egress IPs** (for reputation/warmup continuity and HA) rather than each node
being limited to the IPs physically attached to it. KumoMTA solves this with
**kumo-proxy**: a SOCKS5 proxy-server that owns a set of egress IPs; any node's
`kumod` can emit *through* that proxy, binding one of its IPs as the source
address. iris-rs is the control plane, so its job is to **model** which egress
IPs reach via which proxy and **generate** the corresponding kumod policy.

## What kumo-proxy provides (facts)

- Binary `/opt/kumomta/sbin/proxy-server --listen <IP:PORT>` (e.g. `:5000`),
  run per egress host; **SOCKS5** (preferred) — a PROXY-protocol-v2 (`ha_proxy_*`)
  mode also exists, mainly for migrations.
- kumod routes outbound via `kumo.make_egress_source{…}` returned from the
  `get_egress_source` event. Relevant fields:
  `name`, `ehlo_domain`, `source_address`, `socks5_proxy_server`,
  `socks5_proxy_source_address`, `ha_proxy_server`, `ha_proxy_source_address`,
  `remote_port`, `suspend_when_proxy_unhealthy`, `suspend_when_unplumbed`, `ttl`.
- **Rule:** *each egress IP = its own egress source*; IPv4/IPv6 are separate
  sources (one proxy host can serve both).
- `*_source_address` is the egress IP the proxy binds to reach the destination;
  `*_proxy_server` is the `host:port` of the proxy that hosts that IP.

## How iris-rs models it

Today iris-rs has **VMTAs** (egress IP + EHLO + TLS mode) and **VMTA groups**
(weighted egress pools) — these already map 1:1 to kumod's egress **source** and
**pool**. Add a small, optional proxy facet to the VMTA:

```
VMTA (extended):
  name           # egress source name
  ip_address     # → source_address / *_proxy_source_address (the egress IP)
  ehlo_domain
  tls_mode
  enabled
  proxy_mode     # NEW: none (default) | socks5 | haproxy
  proxy_server   # NEW: host:port of the proxy owning this IP (required if proxy_mode != none)
```

- `proxy_mode = none` → direct (today's behavior, unchanged): source binds
  `source_address = ip_address` locally.
- `proxy_mode = socks5` → `socks5_proxy_server = proxy_server`,
  `socks5_proxy_source_address = ip_address`.
- `proxy_mode = haproxy` → the `ha_proxy_*` equivalents.

Optionally model a first-class **Proxy Server** entity (node → `host:port` →
the egress IPs it hosts) so `proxy_server` can be derived instead of hand-entered,
and so the UI can show which node owns each IP. For the first cut, a plain
`proxy_server` string on the VMTA is enough.

Validation (iris-config/iris-core): `proxy_server` required and well-formed
`host:port` when `proxy_mode != none`; `proxy_mode` is one of the three.

## What iris-policy generates

The deterministic policy generator emits one `make_egress_source` per VMTA in
the `get_egress_source` handler, branching on `proxy_mode`. Direct vs SOCKS5:

```lua
-- proxy_mode = none  (today)
kumo.make_egress_source {
  name = 'vmta-ip-1',
  ehlo_domain = 'mta1.example.com',
  source_address = '203.0.113.5',
}

-- proxy_mode = socks5  (NEW: egress via a proxy that hosts 203.0.113.5)
kumo.make_egress_source {
  name = 'vmta-ip-1',
  ehlo_domain = 'mta1.example.com',
  socks5_proxy_server = '10.0.5.10:5000',       -- proxy_server
  socks5_proxy_source_address = '203.0.113.5',  -- ip_address
}
```

Egress **pools** (VMTA groups) are unchanged — `make_egress_pool` references the
source names with weights exactly as now; a pool can mix direct and proxied
sources.

## Cluster topology this enables

- Each egress host runs `proxy-server --listen <proxyip>:5000` bound to the IPs
  it owns (a dedicated egress host, or each MTA node for its own IPs).
- iris-rs generates **the same policy on every node**: every egress source
  points at the proxy that hosts its IP. Result — **any node can emit from any
  egress IP** (shared pool), which is the point of kumo-proxy.
- **HA caveat to document:** kumo-proxy shares IPs that physically live on the
  proxy hosts. If a proxy host dies, its IPs are unavailable until they float
  elsewhere — so true egress HA still needs floating/secondary IPs or
  dedicated, redundant egress hosts. `suspend_when_proxy_unhealthy` lets kumod
  stop using a source whose proxy is down (surface it in iris-rs status).

## Open items before implementing

- Confirm per-field **types/defaults** from the `make_egress_source` field
  reference pages (not yet read): `socks5_proxy_server`, `socks5_proxy_source_address`,
  `source_address`, `suspend_when_proxy_unhealthy`.
- **Proxy auth**: SOCKS5 RFC1929 username/password is supported
  (`reference/events/proxy_server_auth_rfc1929/`, `start_proxy_listener` options
  `require_auth`/`use_tls`). If used, iris-rs must store the proxy credential as
  an **AES-GCM-encrypted secret** (like mailbox/injection passwords) and inject
  it at render time — never in the committed policy.
- Decide whether iris-rs also **manages/renders the proxy-server side** (the
  systemd env `PROXY_IP`/`PROXY_PORT`, the IP→proxy map) or only the kumod
  egress-source side. Minimum viable = egress-source side only; operators run
  proxy-server themselves.
- e2e: extend the cluster harness with a real `proxy-server` + two egress IPs and
  assert a message injected on node A egresses via node B's IP.

## Scope note

This is **data-plane egress** (VMTA/egress), deliberately **out of scope for spec
002** (control-plane HA). It belongs in a follow-up spec (003) and layers cleanly
on the existing VMTA/VMTA-group model + the deterministic policy generator.
