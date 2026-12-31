# Research: Advanced Message Investigation

## R1 — Where do the facts come from?

**Decision**: from KumoMTA's own log records. `log_parameters.meta` already carries `iris_sender` and `iris_rule` on every record; the policy sets more message meta at reception and lists them there: `iris_via` (the listener, from `received_via`), `iris_auth` (`authz_id` or `authn_id`), `iris_group` (the `tenant` after routing) and `iris_dkim` (`domain/selector` when the message was signed). The record itself already has `peer_address` (submitting client), `created` (submission time), `egress_source`, `source_address` (the address it left from, and the proxy if one was used), `nodeid` and `num_attempts`.

**Rationale**: no second channel, no extra write per message, nothing that can delay mail (FR-007). The log worker already reads these records.

**Alternatives**: a separate "decision" stream written from Lua (one more write per message and one more thing to lose); reading today's configuration at display time (wrong after any change, the reason for this feature).

## R2 — Which record carries them when Reception records are not stored?

**Decision**: every record type carries `meta`, so the facts are taken from whichever record of a message is stored first (a deferred attempt, the delivery, the bounce) and written once into the message's row. "Record message details" is not needed.

**To verify in T002**: that `meta` and `source_address` are present on `Delivery`, `Bounce` and `TransientFailure` records of the trial stack, and that `created` is the reception time.

## R3 — Configuration version of a message

**Decision**: a small log `node_config_versions (node, version, applied_at)`, written when a node has applied a version. The version of a message is the newest entry of its node at or before the message's `created` time, resolved once when the row is first written.

**Rationale**: the policy cannot contain its own version number (the number is given when the rendered text is stored, and rendering must stay deterministic), and a nonce in the policy would break the golden test.

**Limit, stated on the page**: a message received in the seconds while a node applies may be attributed to the neighbouring version.

**Alternative rejected**: writing the snapshot checksum into the policy and mapping it back: the checksum covers the policy text, so it cannot be inside it.

## R4 — Submission ID and siblings

**Decision**: the submission ID is KumoMTA's message id, which is what the SMTP answer (`250 OK ids=…`) and the injection answer return. Search by it is the existing `message_id` filter made prominent. Siblings of one submission are messages with the same `created` second, the same node, the same submitting client and the same `Message-ID` header.

**To verify in T003**: what exactly the SMTP and injection answers return for several recipients, and whether a batch identifier exists that could replace the heuristic. If siblings cannot be told reliably, user story 4 is dropped and said so in the spec, not approximated.

## R5 — Injection credential

**Decision**: the injection door of Iris (spec 035) authenticates the caller itself; it adds the credential's name as message meta `iris_auth` and `iris_via = inject` when it hands the message to KumoMTA.

**To verify in T003**: how Iris hands injected mail to KumoMTA today and whether meta can be set on that path. If not, Submission shows "injection API" without a credential name until it can.

## R6 — Storage

**Decision**: new nullable columns on `mail_records` (one row per message already exists): `submitted_via`, `submitted_by`, `client_address`, `submitted_at`, `vmta_group`, `source_address`, `dkim_identity`, `config_version`, `response_code`. No new table per message, so retention needs no change (FR-008).

**Rationale**: the filters are then plain indexed columns of the table Message Search already reads.

**Alternative rejected**: a JSON column: cheaper to add, but every filter would need an expression index.

## R7 — Keeping the default policy unchanged

**Decision**: global setting `record_message_facts`, default off. Only when on, the template sets the new meta and lists them in `log_parameters`; policy format 7 then. Off renders byte-identically (golden and determinism tests).

**Consequence to tell the operator**: `log_parameters` belongs to the log hook, which KumoMTA reads only at start, so switching this on or off restarts KumoMTA on Apply, as "record message details" does.

## R8 — Search cost

**Decision**: partial indexes on the new columns (`WHERE column IS NOT NULL`), each with `occurred_at`, inside the existing time-range and result limits of Message Search. The attempt-count filter uses the existing `attempt` column.

**To measure in T020**: a week of mail of the trial stack with each filter; the bar is "about the same as today's search" (SC-004).

## Outcome (2026-12-31, trial with real KumoMTA)

- **R1, R2 confirmed.** `log_parameters.meta` accepts KumoMTA's own message meta: `Delivery` and `TransientFailure` records carried `received_via`, `received_from`, `authn_id`, `tenant` and `iris_dkim`, and `source_address.address` as `ip:port`. The policy sets `iris_dkim` and, after a review, `iris_group`: KumoMTA's `tenant` is rewritten to `<group>-pin-<source>` for pinned groups and is empty for the default route, so the group is noted under its own key before that. Both are set to `-` at reception, so that "none" is said by the policy and never concluded from a missing value.
- **R3 changed.** No `node_config_versions` table: KumoMTA's `nodeid` cannot be tied to an Iris node. The version is `max(version)` of `config_versions` created at or before the submission, resolved in the insert statement. A message from before the oldest kept version gets none.
- **R4 dropped.** No batch identifier exists; the hand-off of the injection API returns only counts. User story 4 is not built.
- **R5 not available.** Injected mail is an SMTP submission from Iris; a header carrying the credential name could be forged by any submitter and would leak to recipients while the switch is saved but not applied.
- **R6 changed.** The columns are on `mail_records` and on `mail_events`, because a message has no row in `mail_records` until it is finished. Every stored record carries its facts; one more column, `return_address`.
- **R8.** Indexes only for login and sending IP. Not measured on a large table: the trial had a handful of messages.
- **Found in the trial:** KumoMTA gave two refusals that followed within seconds the same `num_attempts`; the page numbers attempts so that none repeats.
- **After the review:** the "at most N attempts" filter is decided in SQL (it was filtered after paging); "since when" comes from Config History instead of a scan of the mail tables. Filters other than login and sending IP have no index of their own (not measured on a large table).
