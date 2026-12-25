# Phase 0 Research: Behavioral e2e & Integration Tests

All decisions below resolve the Technical Context with no remaining NEEDS CLARIFICATION.

## D1 — Harness language: Rust

**Decision**: Build the runner as a Rust dev/test crate (`tests/e2e-behavior/`).

**Rationale**: The constitution lists Contract/E2E as a Rust test layer (Principle III) and favors
typed boundaries (VI); a Rust `EnvironmentProvider` trait is the natural expression of the spec's
"provider contract". `tests/e2e-cluster/tests/v1_dbnode_loss.rs` is already a scaffolded Rust
scenario explicitly waiting for "the harness runner crate" — this plan is that crate. Gap behaviors
(DKIM verification, metrics parsing, capability gating) are cleaner and safer typed.

**Alternatives considered**: Pure bash (what exists for `m1`–`m8`). Rejected as the *authoritative*
suite: weak typing for the provider contract, no first-class capability-gated skip/tag reporting,
awkward DKIM/metrics assertions. The bash scenarios are retained as the behavioral **oracle** and
for quick manual runs; they are not deleted.

## D2 — Test runner: `libtest-mimic`

**Decision**: Use `libtest-mimic` with `harness = false` test targets.

**Rationale**: The spec requires a dynamic scenario list that is (a) tag-filterable
(standalone/cluster, live/ci-safe), (b) individually skippable **with a recorded reason** when a
provider lacks a capability, and (c) reported like normal `cargo test` output. `libtest-mimic`
provides exactly this (build `Trial`s at runtime, mark `Skipped`), which `#[test]` + `#[ignore]`
cannot (ignore has no reason and no runtime capability check).

**Alternatives**: plain `#[test]`/`#[ignore]` (no dynamic gating/reason); a custom `main()` runner
(reinvents result reporting); `nextest` partitioning (orthogonal; can still run the mimic binary).

## D3 — Environment provider abstraction

**Decision**: A `trait EnvironmentProvider` that yields an environment `Handle` exposing: lifecycle
(`up`/`down`), endpoints (iris API base URL(s), SMTP + HTTP injection), actions (inject message,
apply/reload/restart via iris, force failures), and observation (read maildir file, webhook capture,
kumod log, kumod `/metrics`, Valkey key, Postgres row). Each provider advertises a `CapabilitySet`.
Two impls: `ComposeProvider` (default) and `SshProvider`.

**Rationale**: Directly satisfies FR-024–FR-027. Mirrors what `tests/e2e-mail/scenarios/lib.sh`
already does (`iris_get`, `apply_and_wait_reload`, `sink_behavior`, `suppression_cached`,
`wait_for_mail_record`, `inject`) but moves the docker-specific calls behind the trait so scenarios
never mention docker. The provider is selected by an env var (e.g. `E2E_PROVIDER=compose|ssh`).

**Alternatives**: a shell `provider.sh` indirection (keeps weak typing, no capability types);
hard-coding docker (violates FR-025).

## D4 — Reuse existing stacks and helper services (do NOT reimplement)

**Decision**: The `ComposeProvider` wraps the existing `tests/e2e-mail/docker-compose.mail.yml`
(standalone) and `tests/e2e-cluster/docker-compose.cluster.yml` (cluster) and reuses the helper
services as-is: the controllable SMTP **sink** (`POST /behavior` to force a 550 at RCPT/DATA =
failure injection; `GET /messages`; `POST /reset`), the **injector**, **rspamd**, **seed**, and the
**log bridge**. The proven `m1`–`m8` / `v1`–`v8` scripts are the behavioral oracle each Rust
scenario is checked against.

**Rationale**: FR-028 (reuse fixtures). These services already implement the exact
inject/force-bounce/observe surface the provider needs; the sink's `/behavior` is a ready failure-
injection channel and `/messages` a ready observation channel.

**Alternatives**: new Rust sink/injector (wasted effort, diverges from the oracle).

## D5 — DKIM signature verification

**Decision**: Verify delivered-message DKIM signatures with a pure-Rust verifier (`mail-auth`),
against a test DNS zone (the harness publishes the selector's public key to the test resolver the
existing `tests/e2e-mail/dns` service already provides).

**Rationale**: FR-009 requires the signature to actually *verify*, not just be present. `mail-auth`
is pure-Rust and does DKIM verification. The existing `dns` helper service supplies the TXT record.

**Alternatives**: shelling to `opendkim-testmsg`/`dkimverify` (extra system dep, less portable).

## D6 — Observing egress specifics (EHLO identity, SOCKS proxy, source IP)

**Decision**: Observe on the wire at the sink: the sink records the client's EHLO name and the
source IP it saw; for proxy use, route through the existing SOCKS proxy service and assert the
observed source is the proxy's. Egress pool/source pinning is observed from kumod `/metrics` and the
recorded sink connection metadata.

**Rationale**: FR-007/FR-008/FR-022 require observing *which* source actually sent and that EHLO/
proxy were used; the sink is the on-the-wire vantage point. The `proxy_crossnode.sh` scenario
already exercises the SOCKS path and is the oracle.

**Alternatives**: parsing kumod logs only (less direct for EHLO/source); packet capture (heavy,
non-portable).

## D7 — Loaded-policy checksum integrity

**Decision**: Assert the policy kumod actually loaded corresponds to iris's preview checksum by
comparing iris's `/kumo-config/preview` + `/kumo-config/status` (applied checksum) against the
policy file kumod reads (read via the provider's file/exec channel) and kumod's "config change"
log/metric after reload.

**Rationale**: FR-005 / Principle V made observable. The existing `validate_policy.sh` and
`apply_and_wait_reload` (`grep -c 'config change detected'`) are the oracle for "kumod reloaded".

**Alternatives**: trusting iris's status alone (doesn't prove kumod loaded that exact file).

## D8 — Cluster aggregate throttle & degraded-mode observation

**Decision**: Reuse the `tests/e2e-cluster` stack. Aggregate throttle: set one per-domain limit,
drive injections from all nodes through HAProxy, and assert the combined delivered rate to the sink
over a fixed window stays within the limit (window + tolerance per FR-030). Degraded mode: reuse the
existing `docker kill` of the Postgres node (as in `v1`/`v3`) and assert config writes are gated and
reconcile on restore.

**Rationale**: FR-021/FR-023; `v7_throughput.sh`, `v3_leader_failover.sh`, `v5_config_propagation.sh`
are the oracles.

**Alternatives**: synthetic rate math (doesn't prove cross-node sharing).

## D9 — Secrets handling in tests

**Decision**: Use only test keys/secrets generated per-run; assert (via provider reads of the
rendered policy and the cluster `config_state` snapshot) that no private key / HMAC / webhook secret
appears in plaintext; never print secret values in logs or diagnostic bundles (redact).

**Rationale**: FR-029 + Principle VIII; diagnostic bundles (FR-031) must not become a secret leak.

## D10 — CI vs. live execution

**Decision**: Scenarios are tagged `live` (need real kumod/Valkey/Postgres/rspamd) vs `ci-safe`.
The default `cargo test` builds the harness and runs only the harness library's unit tests + any
`ci-safe` checks; `live` scenarios run in an opt-in job (and locally) selected by tag + provider env.

**Rationale**: FR-004/SC-005 and the assumption that live scenarios should not block every change.

**Alternatives**: running everything in CI (needs the full stack on every PR; slow, flaky).
