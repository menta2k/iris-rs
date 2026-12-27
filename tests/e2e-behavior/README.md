# e2e-behavior — behavioral end-to-end harness (spec 005)

This crate verifies that a **running KumoMTA actually honors iris-generated
configuration** — not merely that iris renders a policy. Each scenario configures a
feature through the iris REST API, applies/reloads kumod, drives real SMTP/HTTP
traffic, and asserts the observable outcome (wire facts at the sink, maildir files,
webhook captures, kumod logs/metrics, Valkey keys, Postgres rows).

The same scenarios run against different environments through a pluggable
`EnvironmentProvider`, so a scenario never assumes Docker or any specific host.

## Quick start

```bash
# Infra-free: the default StubProvider advertises no capabilities, so every live
# scenario is SKIPPED (not failed). This is what plain CI runs — it exercises the
# registry, selection, and library code with no Docker or KVMs.
cargo test -p e2e-behavior

# Library unit tests only:
cargo test -p e2e-behavior --lib
```

To run the live standalone pass against the real compose stack
(`tests/e2e-mail`, project `iris-e2e-mail`), bring that stack up first (see
`tests/e2e-mail/`), then:

```bash
E2E_PROVIDER=compose E2E_ATTACH=1 cargo test -p e2e-behavior --test standalone
```

`E2E_ATTACH=1` attaches to the already-running long-lived dev stack instead of
bringing one up/down. **Never tear that stack down** without `E2E_TEARDOWN=1`.

## Providers (`E2E_PROVIDER`)

| value | provider | notes |
|-------|----------|-------|
| _(unset)_ / anything else | `StubProvider` | infra-free; no capabilities → all live scenarios skip |
| `compose` | `ComposeProvider` | drives the local docker-compose stack (`tests/e2e-mail`, or `tests/e2e-cluster` for the cluster pass) |
| `ssh` | `SshProvider` | drives operator-provided hosts over SSH (`E2E_SSH_HOSTS`/`E2E_SSH_KEY`) |

## Passes (test binaries)

Two `harness = false` binaries, each calling `run_pass`:

- `--test standalone` — single iris + single kumod + deps.
- `--test cluster` — multi-node; requires `MultiNode` (compose `Cluster(n)` or SSH).

A live provider runs scenarios **serially** against one shared environment.

## Tags, selection, and capability gating

Every scenario declares the capabilities it needs. At run time the provider
advertises a `CapabilitySet`; a scenario whose capabilities are **not** all present
is marked **ignored (skipped)** — never failed. This is how a provider that cannot
satisfy a feature (no SOCKS proxy, no DKIM signer, report-only rspamd, …) skips just
that scenario instead of producing a false pass (FR-027).

Scenarios are tagged by pass (`standalone`/`cluster`) and user story (`US1`…`US8`).
Filter with the usual libtest substring, e.g.:

```bash
E2E_PROVIDER=compose E2E_ATTACH=1 cargo test -p e2e-behavior --test standalone -- routing-egress-pin
```

### Capabilities and the env flags that advertise them (compose)

Some capabilities are inferred from the stack; others are **opt-in** via an env flag,
because the scenario reconfigures shared state or needs a stack feature that the
default dev stack runs in a weaker mode:

| capability | advertised when | scenario(s) gated |
|------------|-----------------|-------------------|
| `RealKumod`, `LogRead`, `ValkeyRead`, `PostgresRead`, `Rspamd`, `DnsControl`, `SocksProxy`, `TlsInspect` | always (compose) | US1/US2 outbound |
| `VerpEnabled` | `E2E_VERP` | `verp-rewrite` |
| `DkimSigner` | `E2E_DKIM` | `dkim-sign-verify` |
| `ScanEnrichment` | `E2E_SCAN` | `rspamd-enrich` |
| `FailOpenScan` | `E2E_FAILOPEN` | `rspamd-fail-open` (fast-failing scanner-down) |
| `SmtpAuth` | `E2E_SMTP_AUTH` | `listener-bind-tls-auth` (reconfigures + restarts the submission listener) |
| `Injection` | `E2E_INJECT`, with `docker-compose.inject.yml` | `inject-delivers` (also needs `E2E_SMTP_AUTH` and `E2E_DKIM`) |
| `MaildirRead` | _(stack extension required)_ | `inbound-maildir` |
| `WebhookReceiver` | _(stack extension required)_ | `inbound-webhook-signed` |
| `MultiNode`, `FaultInjectHostDown` | cluster stack (`Cluster(n)`) | US6–US8 cluster |

## Environment variables

Connection/selection:

- `E2E_PROVIDER` — `compose` | `ssh` | _(stub)_.
- `E2E_ATTACH` — attach to a running stack instead of up/down (compose).
- `E2E_TEARDOWN` — allow the provider to tear the stack down on `down()`.
- `E2E_COMPOSE_FILE`, `E2E_COMPOSE_PROJECT`, `E2E_KUMOD_SERVICE` — compose overrides.
- `E2E_IRIS_API` — iris API base URL(s), comma-separated for cluster nodes.
- `E2E_SMTP_INJECT`, `E2E_HTTP_INJECT`, `E2E_SINK_URL`, `E2E_RSPAMD_CTRL` — endpoints.
- `E2E_ADMIN_USER`, `E2E_ADMIN_PASS` — iris credentials (dev bypass used otherwise).

SSH provider:

- `E2E_SSH_HOSTS` — target hosts, `E2E_SSH_KEY` — key path, `E2E_SSH_CAPS` — the
  capability set those hosts satisfy.

Capability opt-ins / tuning:

- `E2E_SMTP_AUTH`, `E2E_INJECT`, `E2E_DKIM`, `E2E_VERP`, `E2E_SCAN`, `E2E_ENRICH`, `E2E_FAILOPEN`.
- `E2E_DKIM_DOMAIN`, `E2E_SHARED_EHLO`, `E2E_TRANSACTIONAL_EHLO`, `E2E_PROXY_SOURCE_IP`
  — expected wire facts for the seeded stack.

## Scenario ↔ oracle map

The authoritative catalog — each scenario's spec traceability (FR), required
capabilities, and the existing bash oracle it mirrors — is
[`specs/005-behavioral-e2e-tests/contracts/scenario-catalog.md`](../../specs/005-behavioral-e2e-tests/contracts/scenario-catalog.md).
The provider contract is
[`contracts/provider-contract.md`](../../specs/005-behavioral-e2e-tests/contracts/provider-contract.md).

## Adding a scenario

1. Write `fn my_scenario(p: &dyn EnvironmentProvider) -> anyhow::Result<()>` in
   `src/scenarios/mod.rs`. Configure via `p.iris_post/iris_patch/iris_delete`,
   apply with `p.apply_and_reload`/`p.restart`, inject with `p.inject`, and assert
   on `p.observe(...)`. **Assert behavior only** — no `docker`, container names, or
   host paths in scenario code (that is the provider's job), so the same scenario
   runs under every provider (FR-025).
2. Register it in `scenarios::all()` with a stable `id`, a `title`, `tags`
   (`live(Story::UsN)` or `cluster(...)`), and `required: req(&[Capability::…])`.
3. Clean up after yourself: a scenario must leave the environment as it found it
   (restore any config it changed, delete any resource it created) so scenarios stay
   independent and order-free.
4. Add a row to `scenario-catalog.md`.

## Diagnostics

When a live scenario fails, the harness captures a `DiagnosticBundle` (the loaded
policy, kumod logs, and relevant metrics) to aid debugging — see `src/diag.rs`.
