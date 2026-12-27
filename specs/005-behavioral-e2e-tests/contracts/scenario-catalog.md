# Contract: Scenario Catalog

The enumerated behavioral scenarios, their spec traceability, tags, required capabilities, and the
existing bash oracle each is checked against. IDs are stable. `Live` unless noted; `Standalone`
unless `Cluster`.

## Standalone — US1 outbound behavior

| id | asserts (FR) | required capabilities | oracle |
|----|--------------|-----------------------|--------|
| `config-load-checksum` | kumod loads applied policy, no error; loaded policy == preview checksum (FR-005) | RealKumod, LogRead, MetricsRead | `validate_policy.sh`, `apply_and_wait_reload` |
| `listener-bind-tls-auth` | listener on bind/port, TLS mode, AUTH required when set (FR-006) | RealKumod | `m1_routing.sh` setup |
| `routing-egress-pin` | matching mail egresses from configured pool/source; non-matching does not (FR-007) | RealKumod, ControllableSink | `m1_routing.sh`, `m1c_sender_ip.sh` |
| `vmta-ehlo-proxy-tls` | EHLO identity on wire, TLS mode enforced, SOCKS proxy used (FR-008) | RealKumod, ControllableSink, SocksProxy | `proxy_crossnode.sh`, `m4b_require_tls.sh` |
| `dkim-sign-verify` | outbound signed with selector, signature verifies; no private key in policy (FR-009, FR-029) | RealKumod, ControllableSink | (new — static side in `iris-policy` dkim tests) |
| `inject-delivers` | message accepted by `/inject` is DKIM signed, routed and delivered; suppressed recipient and disallowed `From` domain are reported (spec 010 FR-001, FR-002) | RealKumod, ControllableSink, Injection, SmtpAuth, DkimSigner | (new) |
| `per-domain-tls` | per-domain egress TLS policy enforced (FR-010) | RealKumod, ControllableSink | `m4b_require_tls.sh` |

## Standalone — US2 bounce → suppression loop

| id | asserts (FR) | required capabilities | oracle |
|----|--------------|-----------------------|--------|
| `verp-rewrite` | return-path rewritten to `b+<hmac>.<msgid>@<bounce_domain>`; bounce domain accepted (FR-011) | RealKumod, ControllableSink | `m6_verp.sh` |
| `verp-bounce-suppress` | forced async bounce caught via VERP, correlated, recipient auto-suppressed, later send rejected at SMTP time (FR-011, FR-017) | RealKumod, ControllableSink, Valkey | `m2_bounce.sh`, `m6_verp.sh` |
| `bounce-rules-action` | `5.1.1` → suppress vs `5.2.2` → retry per configured rules (FR-012) | RealKumod, ControllableSink, Postgres | `m2_bounce.sh`, `m2b_dsn.sh` |

## Standalone — US3 inbound + spam enrichment

| id | asserts (FR) | required capabilities | oracle |
|----|--------------|-----------------------|--------|
| `inbound-maildir` | file written at templated path, secure modes (FR-013) | RealKumod, MaildirRead | `m7_inbound.sh` |
| `inbound-webhook-signed` | POST message/rfc822 with verifying signature; retry on non-2xx (FR-014) | RealKumod, WebhookReceiver | `m7_inbound.sh` |
| `rspamd-enrich` | spam headers per verdict + mode; scan-result streamed (FR-015) | RealKumod, Rspamd | `m5_rspamd.sh`, `m8_scan.sh` |
| `rspamd-fail-open` | scanner down → mail never blocked/dropped (FR-016) | RealKumod, Rspamd, ControllableSink | `m8_scan.sh` |

## Standalone — US4 service control

| id | asserts (FR) | required capabilities | oracle |
|----|--------------|-----------------------|--------|
| `reload-no-drop` | reload applies new config without dropping an in-flight session (FR-018) | RealKumod, LogRead | `apply_and_wait_reload` |
| `restart-reapply` | restart bounces process, returns on new config, no policy error (FR-018) | RealKumod, LogRead | (new) |

## US5 provider portability (meta)

| id | asserts (FR) | required capabilities | notes |
|----|--------------|-----------------------|-------|
| `provider-contract` | advertised capabilities each work once (up/inject/apply/force-bounce/observe/down) (FR-024–027, SC-003) | (provider-advertised) | runs per `E2E_PROVIDER`; conformance gate |
| `capability-skip` | a scenario needing an unavailable capability is skipped with a reason, others run (FR-027, SC-004) | none | may run `CiSafe` with a stub provider |

## Cluster — US6 propagation & secrets

| id | asserts (FR) | required capabilities | oracle |
|----|--------------|-----------------------|--------|
| `cluster-config-propagation` | change on one node adopted by all; epoch advances; behavior changes everywhere (FR-019) | MultiNode, RealKumod, Postgres | `v5_config_propagation.sh` |
| `cluster-secret-materialization` | per-node 0600 secret files; consistent behavior; no plaintext in snapshot (FR-020, FR-029) | MultiNode, RealKumod | (new + snapshot read) |

## Cluster — US7 throughput controls

| id | asserts (FR) | required capabilities | oracle |
|----|--------------|-----------------------|--------|
| `cluster-aggregate-throttle` | one per-domain limit caps aggregate send across nodes (FR-021) | MultiNode, RealKumod, ControllableSink, MetricsRead | `v7_throughput.sh` |
| `cluster-source-pinning` | one message stays on one source across retries; different messages spread (FR-022) | MultiNode, RealKumod, ControllableSink | (new) |

## Cluster — US8 degraded mode

| id | asserts (FR) | required capabilities | oracle |
|----|--------------|-----------------------|--------|
| `cluster-degraded-gating` | config writes gated when Postgres down; reconcile from config_state on restore (FR-023) | MultiNode, RealKumod, Postgres, FaultInjectHostDown | `v1_dbnode_loss.rs`, `v3_leader_failover.sh` |

**Coverage check (SC-002)**: every behavior in User Stories 1–4 and 6–8 appears above; US5 is the
portability meta-suite. New (no bash oracle) scenarios are flagged `(new)` and get a fresh TDD
scenario plus, where a pure-logic part exists (e.g. DKIM verify helper), a harness unit test.
