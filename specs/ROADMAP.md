# Iris roadmap

Based on the functional review of 2026-12-26, checked against the code. All specs are written.

## Written

| Spec | Goal | First release |
|---|---|---|
| [009 Runtime reliability](./009-runtime-reliability/spec.md) | No lost suppressions, self-recovery, live settings, worker health | US1 + US2 |
| [010 Live integrations](./010-live-integrations/spec.md) | No false success; real injection, mailboxes, certificates, notifications, retention | US1 |
| [011 Config history](./011-config-history/spec.md) | Apply what was reviewed; versions, comparison, restore | US1 |
| [012 Message timeline](./012-message-timeline/spec.md) | Find a message and see what happened to it | US1 |
| [013 Provider analytics](./013-provider-analytics/spec.md) | Rates by mailbox provider and sending IP; correct dashboard | US1 |
| [014 Queue management](./014-queue-management/spec.md) | Queues of all nodes; actions that do what they say | US1 |
| [015 Alerting](./015-alerting/spec.md) | Notice problems, notify, handle | US1 |
| [016 IP reputation and warm-up](./016-ip-reputation-warmup/spec.md) | Warm-up that limits mail; health per IP | US1 |
| [017 Node maintenance](./017-node-maintenance/spec.md) | Drain a node; apply node by node | US1 |
| [018 Domain health and suppressions](./018-domain-health-suppressions/spec.md) | Lookup, import, bounce rules that work, domain checks, key rotation | US1 |
| [019 Policy simulator](./019-policy-simulator/spec.md) | Explain what would happen to a message | US1, US2 |
| [021 Routes between nodes](./021-cluster-proxy/spec.md) | Check the routes through kumo-proxy; set it up with one command | US1, US2 |
| [022 KumoMTA on every node](./022-mta-check/spec.md) | See whether KumoMTA, rspamd and kumo-proxy work on each node; connect KumoMTA with one command | US1, US2, US3 |

**Order**: 012, 013, 014, 017, 018, 015, 016, 019. Alerting comes late because it watches what the others record; warm-up needs the statistics of 013. Migration numbers follow this order: 0027 to 0034.

Menu changes happen as each spec lands.

## Found while planning

Checked against the code and kumod 2026.12.14:

- A suspended queue resumes by itself after 5 minutes, and a bounced queue keeps bouncing new mail for 5 minutes (014).
- Warm-up schedules and bounce rules are stored but have no effect (016, 018).
- The bounce total on the dashboard is always 0 (013).
- "Retry now" through `kcli` can hide the later delivery (012).

## To be decided

- KumoMTA TSA for warm-up: keep the warm-up of Iris and add TSA as a brake? See [docs/tsa-warmup-eval.md](../docs/tsa-warmup-eval.md).

## Decisions

- **Multi-tenant**: dropped by the owner on 2026-12-26. No spec should add tenant fields.
- **DNS provider** for certificates (010): Cloudflare, chosen by the owner on 2026-12-26.
- **Hard bounces** (009): suppress only when the recipient is at fault, decided by the owner on 2026-12-26.
- **Injection API** (010 US1): not in use yet, but will be once it works. Nothing may send through it before then, because mail is discarded.

## Rules for every spec

- Tests first; PG and Redis tests must run, not skip.
- The default generated policy stays byte-identical.
- Secrets never appear in policy, audit, versions or responses.
