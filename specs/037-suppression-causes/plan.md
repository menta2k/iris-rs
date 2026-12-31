# Implementation Plan: Suppression by cause

**Branch**: `037-suppression-causes` | **Spec**: [spec.md](spec.md) | **Date**: 2026-12-30

## Summary

A failure gets a cause from its answer (`iris-core::cause`). A policy per cause says whether and when it suppresses. Failed attempts are counted as well as final failures. The generated KumoMTA policy gains three optional parts: failed attempts are shipped although details are not recorded, a waiting message for a suppressed recipient ends at its next failed attempt, and mail for a domain that does not exist is refused when it arrives. A fourth optional part sets how long mail is retried. With none of them the policy is byte-identical.

## Research (tried against KumoMTA 2026.12.14 in a container)

- **Ending one waiting message**: `kumo.reject(550, text)` inside the `requeue_message` event ends that message and logs a `Bounce` with `text`. The event runs after every failed attempt, also for a failed MX lookup. The admin bounce command works only per queue, domain, tenant or campaign, so it is not used.
- **A domain that does not exist**: `kumo.dns.lookup_mx(domain)` raises an error whose text ends in `NXDOMAIN`; a domain with a null MX returns `hosts = { "." }`. Other errors (timeouts, SERVFAIL) have other texts and accept the mail. Failed lookups are cached by KumoMTA. A domain without MX but with an address resolves normally. "Neither a mail server nor an address" is reported by KumoMTA as `NXDOMAIN` too in the cases tried; other shapes are left to delivery.
- **Retry time**: `max_age` in `make_queue_config` ends a message with an `Expiration` record at the first attempt after that age. It is read when a queue is made and refreshed with the configuration, so it also holds for waiting mail after a reload.
- **Today's judgement** (`bounce_fault`, `decide`): codes x.1.1, x.1.2, x.1.3, x.1.6, x.1.10 and x.2.1 and some wording mean "recipient" and suppress at once; a full mailbox is "unclear" and counts towards the global threshold. The defaults of the causes repeat this.

## Design

### Cause (`crates/iris-core/src/cause.rs`)

`Cause`: `DomainMissing`, `MailboxMissing`, `MailboxFull`, `MailboxDisabled`, `Content` (spam or policy), `SenderBlocked`, `Temporary`, `Unknown`. `recognise(answer) -> Cause` uses the first specific enhanced code, then wording, reusing `status_codes` and `without_addresses` of `bounce_fault`. Only the first four can have a suppressing policy (`Cause::can_suppress`).

A bounce rule gets an optional `cause`. With it, a matching answer has that cause and the cause's policy decides; without it the rule acts as before. This is the migration of FR-021: nothing is rewritten.

### Policy (`cause_policies` table, `crates/iris-core/src/cause_policy.rs`)

`cause` (key), `mode` (`off`, `watch`, `on`), `threshold` (1–100), `period_secs` (null with threshold 1, else 60–2,592,000), `durations` (1–3 integers of seconds, 0 = for good). Seeded by the migration; the durations of "mailbox does not exist" and "mailbox disabled" come from `global_settings.suppression_ttl_secs`, and their mode is `off` if hard bounces are not suppressed today.

### Deciding (`crates/iris-workers/src/settings.rs`)

1. The first enabled rule that matches: with a cause → that cause; without → the rule's own effect as before (final failures only).
2. Else `recognise`.
3. Policy of the cause `on` → `IngestEffect::CauseFailure`. `watch` → the same with `watch: true`, and for a final failure the judgement of before. `off`, `Unknown` or a cause that cannot suppress → as before for a final failure, nothing for an attempt.

### Storing (`crates/iris-db/src/repo/cause_effect.rs`, migration 0044)

- `cause_failures (address, cause, at)`: one row per counted failure. Deleted by a delivery to the address, when a suppression is made, and after 30 days.
- `cause_history (address, cause, step, last_at)`: the escalation. Forgotten after one year.
- `cause_events (at, cause, address, kind)` with kind `suppressed` or `would`: what the page lists.
- `cause_stats (day, cause, failures, suppressed, would)`: the numbers of the page.
- A whole domain is the suppression entry `@domain`; the Redis key is `suppress:@domain`.
- A suppression never replaces an entry that ends later or not at all, or that has another source than `cause` (FR-012).
- All in the transaction that stores the event, so an event counted twice is impossible.

Attempts: `IngestRepository::ingest_attempt(record, key, effect, store)`. `store` is false if message details are not recorded; then only the effect is applied, deduplicated by a row in `cause_seen (event_key, at)` kept for two days.

### Policy template (format 5)

`ResolvedGlobalSettings.causes` (`count_attempts`, `end_waiting`, `refuse_missing_domains`) and `max_retry_secs`, all left out of the JSON when unset.

- Log filter: with `count_attempts` and without recording, only `Reception` is dropped.
- `requeue_message`: if the recipient or `@domain` is suppressed, `kumo.reject(550, '5.1.1 iris: recipient is suppressed')`.
- `smtp_server_message_received`: lookup of the recipient domain as described under Research; `550 5.1.2 iris: domain <d> does not exist` or `556 5.1.10 iris: domain <d> accepts no mail`. Mail of inbound routes is exempt, as with suppressions. The suppression check also asks for `@domain`.
- `get_queue_config`: `max_age`.

A bounce whose text starts with `5.1.1 iris: recipient is suppressed` has no effect of its own when ingested.

### API

- `GET /api/v1/suppression-causes`: policies, numbers of 7 days, the latest 100 events. `mail:read` for the addresses.
- `PUT /api/v1/suppression-causes/{cause}`: a policy; audited; permission of bounce rules.
- `POST /api/v1/bounce-rules/try` additionally returns the cause and what its policy does, for a final failure and for an attempt.
- Bounce rules: `cause`.
- Global settings: `max_retry_secs` (null or 600–2,592,000), applies with Apply config.
- Mail records and message timelines: `cause`, computed from the answer when read.

### Frontend

- New page Monitoring → Suppression Causes: one row per cause with mode, threshold, period, durations and the numbers; the list of events; "Try an answer".
- Bounce Rules: a cause per rule. Operations Console: "Retry mail for". Mail Logs and Message Search: the cause. Suppressions: the reason already carries cause, failures and step.

## Constitution check

- Test first: recognition corpus, policy decisions, storing, policy rendering and the API each start with a failing test.
- Deterministic policy: every new part is optional and lint-gated; golden test for the unchanged default.
- Small modules: new files; nothing existing grows past 800 lines.
- Security: answers of other servers are untrusted text: only matched and shown escaped; the domain goes into Lua through `lua_str`-safe paths only (it is read from the message at run time, never rendered).

## Out of scope

Per-destination retry time; operator-defined causes; changing sending rates by cause.
