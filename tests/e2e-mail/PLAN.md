# Mail-routing e2e harness (`tests/e2e-mail`)

Real-`kumod` end-to-end tests that prove iris-rs **routes and egresses mail
correctly** — including cross-node egress through **kumo-proxy**. This is the
mail-data-plane counterpart to `tests/e2e-cluster` (which proves control-plane
HA). Where the cluster harness runs `kumod` as a stub, this harness runs a
**real `kumod`** driven by iris's live policy apply.

Source of the scenarios: `docs/original-iris-mail-routing-e2e.md` (the analysis
of the Go iris e2e), mapped to iris-rs.

Safety: only RFC 2606 reserved domains (`*.test`) and RFC 5737 / RFC 1918
reserved IPs. Nothing leaves the compose network.

---

## Routing oracle

The harness never trusts logs alone to decide "did it route right?". The
**capturing SMTP sink** (`sink/smtp_sink.py`) records, per delivered message,
the **EHLO name** the client announced and the **peer source IP** of the TCP
connection. Those two facts are the oracle:

- **EHLO** proves which VMTA (egress identity) carried the mail — iris renders a
  distinct `ehlo_domain` per VMTA (`<vmta>.egress.test`).
- **peer source IP** proves which host did the egress. For a direct VMTA that's
  the sending node's VMTA IP; for a **kumo-proxy** VMTA it's the *proxy host's*
  IP — i.e. a different cluster node. That IP difference is the cross-node proof.

Bounce/DSN/FBL behaviour is driven by programming the sink (`POST /behavior`)
and the rspamd stub (`POST /verdict`), then asserting on iris's persisted
records (`mail_records`, `bounce_records`, `dsn_messages`, `feedback_reports`)
and the sink's capture.

---

## Topology (`docker-compose.mail.yml`)

A 2-node cluster on a fixed subnet (`10.70.0.0/24`) so IPs are assertable.

| Service        | IP            | Role |
|----------------|---------------|------|
| `pg`           | 10.70.0.2     | PostgreSQL/TimescaleDB (schema + observability) |
| `valkey`       | 10.70.0.3     | Valkey (streams + cache) |
| `dns`          | 10.70.0.53    | dnsmasq: authoritative for the `*.test` zones (DNS-free routing) |
| `sink`         | 10.70.0.9     | capturing SMTP sink + HTTP control (the oracle) |
| `rspamd`       | 10.70.0.10    | fake rspamd `/checkv2` |
| `iris-1`       | 10.70.0.21    | iris node A (live kumod mode) |
| `kumod-1`      | 10.70.0.31    | real kumod for node A; submission :2525 |
| `proxy-1`      | 10.70.0.41    | kumo-proxy for node A (SOCKS5 :5000) |
| `iris-2`       | 10.70.0.22    | iris node B |
| `kumod-2`      | 10.70.0.32    | real kumod for node B; submission :2525 |
| `proxy-2`      | 10.70.0.42    | kumo-proxy for node B (SOCKS5 :5000) |

VMTA egress IPs are additional addresses in the same subnet (e.g. `10.70.0.51`,
`10.70.0.52`) so the sink can distinguish them.

### DNS-free routing (no real DNS, no `Test` resolver dev-build dependency)

Each `kumod` container gets `dns: [10.70.0.53]` in compose, pointing its
resolver at **dnsmasq**. dnsmasq (`dns/dnsmasq.conf`) answers:

```
mx-host=sink.test,mx.sink.test,10      # MX 10 mx.sink.test
address=/mx.sink.test/10.70.0.9        # A -> sink
address=/node-a.test/10.70.0.31        # inter-node names if needed
```

So `kumod` resolves `sink.test`'s MX to the sink with **no Lua resolver
override** and no dev build — the stable-build-safe approach. (The
`kumo.dns.configure_resolver{ Test = ... }` form documented at
<https://docs.kumomta.com/reference/kumo.dns/configure_resolver/> needs a dev
build, so we avoid it.)

### How iris drives a real kumod

- iris runs with `kumomta.stub = false`, so it uses `LiveKumoMta`
  (`crates/iris-mta/src/live.rs`): it writes the rendered policy to a path on a
  **shared volume** mounted into the `kumod` container, then fires the
  reload/restart hook.
- **Reload** = write the policy file; `kumod`'s config monitor (watching the
  policy glob) reloads it. `reload_url`/`reload_command` optional.
- **Restart** (init-block change — a new listener) = iris runs the configured
  restart hook. In the harness the hook poke a tiny supervisor that re-execs
  `kumod` (see `kumod/entrypoint.sh`). iris already decides reload-vs-restart
  from the init-block checksum and flags `manual_restart_required` if no restart
  hook — scenario M4 asserts this.

---

## Scenario matrix

Each scenario: reset sink + rspamd, seed iris config via REST + apply, inject,
then assert on the sink capture and iris's persisted records.

### M1 — routing selects the right VMTA/egress (EHLO + source-IP oracle)
- **M1a mailclass → pool**: two pools (`transactional`, `bulk`) each with a
  distinct VMTA; an `X-Mail-Class` header (or recipient domain) routes to one.
  Assert sink EHLO == the expected VMTA's `ehlo_domain` and `peer_ip` == that
  VMTA's IP.
- **M1b weighted pool**: a pool with two VMTAs weighted 1:3; inject N; assert
  the sink's EHLO distribution matches the weights within tolerance.
- **M1c sender/recipient routing**: route by sender domain and by recipient
  domain; assert the chosen VMTA.

### M2 — bounces / DSN / VERP
- Program the sink to 550 a recipient at RCPT (hard bounce) and 451 another
  (transient). Inject; assert `bounce_records` classification (IANA
  permanent/transient) and a DSN in `dsn_messages`; assert VERP return-path
  shape on the retry.

### M3 — FBL / ARF
- Feed an ARF/FBL complaint (inject to iris's FBL ingest path or drop an ARF
  message); assert a `feedback_reports` row and that the complained address is
  actioned per policy.

### M4 — logging + policy validation + counters + reload/restart
- Inject a known message; assert a `mail_records` row with the right
  disposition and that dashboard counters increment.
- `kumod --validate` the iris-generated policy (a real kumod parses it) — the
  render/lint gate end-to-end.
- Change a VMTA (reload-only): assert apply returns `restarted:false`. Add a
  listener (init-block change): assert `restarted:true` (hook fired) or
  `manual_restart_required:true` when no restart hook.

### Cross-cutting — TLS + rspamd enforce
- Require-TLS egress: sink advertises STARTTLS; assert delivery used TLS
  (sink records it). With TLS required and sink refusing STARTTLS, assert hold.
- rspamd enforce: set verdict `reject`; assert the message is rejected/quarantined
  and recorded, not delivered to the sink.

### **Headline — cross-node kumo-proxy egress**
- VMTA `v-shared` on node A has `proxy_server = proxy-2:5000` (node B's
  kumo-proxy) and VMTA IP `10.70.0.52` (bound on node B's host).
- Inject to node A's `kumod-1`. iris's policy makes node A's kumod egress the
  message **through node B's SOCKS5 proxy**.
- Assert the sink sees `peer_ip == 10.70.0.42` (proxy-2) — proving the egress
  physically left via node B, not node A. This is the cluster-shared-egress
  capability (Phase 0) proven end-to-end.

---

## Harness primitives (status)

| Primitive | File | Status |
|-----------|------|--------|
| Capturing SMTP sink (EHLO + source-IP oracle, programmable 4xx/5xx) | `sink/smtp_sink.py` | ✅ built + smoke-tested |
| SMTP injector | `inject/smtp_inject.py` | ✅ built + smoke-tested |
| Fake rspamd `/checkv2` (programmable verdict) | `rspamd/rspamd_stub.py` | ✅ built + smoke-tested |
| dnsmasq test zones | `dns/dnsmasq.conf` | ⏳ scaffold |
| kumod entrypoint/supervisor (reload+restart) | `kumod/entrypoint.sh` | ⏳ scaffold |
| compose topology | `docker-compose.mail.yml` | ⏳ scaffold |
| iris config seeder (REST) | `seed/seed.sh` | ⏳ scaffold |
| scenario runner | `scenarios/*.sh`, `run.sh` | ⏳ scaffold |

### Prerequisites already landed in iris (committed)
- **kumo-proxy VMTA capability** — `Vmta.proxy_server` → SOCKS5 egress source in
  the generated policy (migration 0011, repo/API, render tests). Commit `c5dc07b`.
- **Live kumod adapter** — `LiveKumoMta` writes the policy + runs reload/restart
  hooks; wired when `kumomta.stub=false`. Commit `3fe0af7`.

## Remaining work (live bring-up)
The orchestration (dnsmasq, kumod entrypoint, compose, seeder, scenarios) is
built against a **real `kumod` image** and needs iterative validation with
containers actually running — pull `ghcr.io/kumocorp/kumomta`, boot the stack,
and turn each scenario green. The policy-render path and the reload/restart
decision are already unit-tested; the live step proves `kumod` accepts the
generated policy and that the oracle sees the expected IPs/EHLOs.
