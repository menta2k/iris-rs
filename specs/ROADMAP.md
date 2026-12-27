# Iris roadmap

Based on the functional review of 2026-12-26, checked against the code. Specs 009 to 011 are written in full. The rest are briefs, to be detailed when reached.

## Written

| Spec | Goal | First release |
|---|---|---|
| [009 Runtime reliability](./009-runtime-reliability/spec.md) | No lost suppressions, self-recovery, live settings, worker health | US1 + US2 |
| [010 Live integrations](./010-live-integrations/spec.md) | No false success; real injection, mailboxes, certificates, notifications, retention | US1 |
| [011 Config history](./011-config-history/spec.md) | Apply what was reviewed; versions, comparison, restore | US1 |

**Order**: 009 US1 and US2, 010 US1, 011 US1, and the remaining stories by priority. Migration numbers follow the order of merging.

## Briefs

**012 Message timeline.** Search a message and see its events in order. Today one row is kept per message and the policy drops receptions and retries, because all events share KumoMTA's message id. This needs an event table with its own identity, an opt-in policy change and a storage estimate.

**013 Provider analytics.** Delivery, deferral, bounce and complaint rates by mailbox provider and source IP. Uses 012's events and TimescaleDB aggregates. Extends the Dashboard.

**014 Queue management.** Queues across all nodes with age, growth, last error and retry. Extends the existing queue list and its suspend, resume and bounce actions.

**015 Alerting.** Rules, acknowledgement, silencing, recovery and an incident timeline next to configuration versions. Needs 009, 010 and 011.

**016 IP reputation and adaptive warm-up.** One page per sending IP; pause warm-up on bad signals. Extends existing schedules with pause and resume. Needs 013.

**017 Node maintenance and rolling deployment.** Drain a node, apply node by node, stop on failure. Needs 011.

**018 Domain health and suppression center.** Scheduled domain checks, DKIM rotation, suppression search, import and export, "why is this address suppressed?", and making the Bounce Rules page take effect, which it does not today. Extends Domain Readiness, DMARC and Suppressions. Needs 009.

**019 Policy simulator.** Explain what would happen to a message. Should run the generated policy itself rather than copy its logic, so the two cannot disagree.

Menu changes happen as each spec lands.

## Decisions

- **Multi-tenant**: dropped by the owner on 2026-12-26. No spec should add tenant fields.
- **DNS provider** for certificates (010): Cloudflare, chosen by the owner on 2026-12-26.
- **Hard bounces** (009): suppress only when the recipient is at fault, decided by the owner on 2026-12-26.
- **Injection API** (010 US1): not in use yet, but will be once it works. Nothing may send through it before then, because mail is discarded.

## Rules for every spec

- Tests first; PG and Redis tests must run, not skip.
- The default generated policy stays byte-identical.
- Secrets never appear in policy, audit, versions or responses.
