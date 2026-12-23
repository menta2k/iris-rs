# Quickstart: Running the Behavioral e2e Suite

This is a validation/run guide. Implementation details live in `tasks.md`. Contracts are in
`contracts/`; types in `data-model.md`.

## Prerequisites

- Rust toolchain (pinned by `rust-toolchain.toml`).
- For the **compose** provider (default): Docker + Docker Compose. Reuses
  `tests/e2e-mail/docker-compose.mail.yml` (standalone) and
  `tests/e2e-cluster/docker-compose.cluster.yml` (cluster).
- For the **ssh** provider: reachable KVMs/hosts with iris + kumod + deps installed, and SSH access
  configured (host list + key via env). The maintainer supplies these.

## Build & fast checks (no infra)

```bash
# Build the harness and run its library unit tests (provider selection, capability matching,
# registry, DKIM/metrics/observe helpers, diagnostics). No Docker/KVM needed.
cargo test -p e2e-behavior
```

A plain `cargo test` across the workspace MUST NOT require Docker or KVMs: live scenarios are gated
behind tags/env and skip when their capabilities are absent.

## List scenarios and their tags

```bash
# libtest-mimic lists trials; each prints its id and tags (standalone/cluster, live/ci-safe, USn).
cargo test -p e2e-behavior --test standalone -- --list
cargo test -p e2e-behavior --test cluster    -- --list
```

## Standalone pass (compose provider)

```bash
export E2E_PROVIDER=compose
# Bring up / tear down is handled by the provider; scenarios select themselves by capability.
cargo test -p e2e-behavior --test standalone -- --include-ignored
```

Expected: every US1–US4 scenario whose capabilities the compose stack satisfies runs and passes;
any it cannot satisfy (e.g. no SOCKS proxy if that service is off) is reported **skipped with a
reason**, not failed (SC-004). On a failure, a diagnostic bundle (loaded policy + kumod logs +
metrics, secret-redacted) is written for that scenario (FR-031).

## Cluster pass (compose provider)

```bash
export E2E_PROVIDER=compose
cargo test -p e2e-behavior --test cluster -- --include-ignored
```

Expected: US6–US8 scenarios run against the 3-node stack; `cluster-aggregate-throttle` caps the
combined send rate within the configured limit over its observation window; degraded-mode gating and
reconcile pass; secrets never appear in the published snapshot.

## Same suite on KVMs (ssh provider)

```bash
export E2E_PROVIDER=ssh
export E2E_SSH_HOSTS="node1.example.test,node2.example.test,node3.example.test"
export E2E_SSH_KEY=~/.ssh/e2e_kvm
# Identical scenario binaries — no scenario edits. Capabilities the KVMs don't expose skip.
cargo test -p e2e-behavior --test standalone -- --include-ignored
cargo test -p e2e-behavior --test cluster    -- --include-ignored
```

Expected (SC-003): the identical scenario set executes against the SSH provider with zero
scenario-level changes; differences surface only as capability-gated skips.

## Provider conformance gate

```bash
# Proves a provider honors the contract (up / inject / apply / force-bounce / observe / down).
E2E_PROVIDER=compose cargo test -p e2e-behavior --test standalone -- provider-contract
E2E_PROVIDER=ssh     cargo test -p e2e-behavior --test standalone -- provider-contract
```

## Filtering by tag

```bash
# Run only CI-safe checks (no live infra):
cargo test -p e2e-behavior -- ci-safe
# Run a single scenario by id:
E2E_PROVIDER=compose cargo test -p e2e-behavior --test standalone -- verp-bounce-suppress
```

## Relationship to existing harnesses

The bash scenarios under `tests/e2e-mail/scenarios/` (`m1`–`m8`) and `tests/e2e-cluster/`
(`v1`–`v8`) remain as the behavioral **oracle** and for quick manual runs. This suite drives the
same compose stacks through the typed provider and is the authoritative, tagged, capability-gated
version. The scaffolded `tests/e2e-cluster/tests/v1_dbnode_loss.rs` drops into this harness.

## Success signals (maps to spec Success Criteria)

- All catalog scenarios implemented and green on ≥1 standalone env and ≥1 multi-node env (SC-001).
- US1–US4 behaviors all covered standalone (SC-002).
- Identical scenarios pass on two providers with no edits; differences are skips only (SC-003/004).
- Every scenario filterable by tag (SC-005).
- Any failure yields a secret-redacted diagnostic bundle (SC-007).
- `cargo test` default output (render/golden/determinism) unchanged (SC-008).
