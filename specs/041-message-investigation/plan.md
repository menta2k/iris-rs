# Implementation Plan: Advanced Message Investigation

**Branch**: `041-message-investigation` | **Date**: 2026-12-31 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `/specs/041-message-investigation/spec.md`

## Summary

One page per message tells its story in four parts, with the facts as they were when it was
handled, and Message Search gains filters on those facts. Almost everything needed is already in
KumoMTA's log records; the work is to make the policy name four more facts per message, keep them
on the message's existing row, note which configuration version each node ran when, and build the
page and filters on top.

## Technical Context

**Language/Version**: Rust (workspace toolchain), TypeScript + Vue 3

**Primary Dependencies**: axum, sqlx, minijinja (policy template); no new crates

**Storage**: PostgreSQL: nine nullable columns on `mail_records`, one small table `node_config_versions`, one boolean on `global_settings`; migration `0047_message_investigation.sql`

**Testing**: cargo test (unit, PG repository and contract tests, policy render, golden and determinism tests), vitest, one live scenario in `tests/e2e-behavior`

**Target Platform**: Linux server; single node and cluster

**Project Type**: web service + web frontend

**Performance Goals**: a search with the new filters over the last week about as fast as today's (SC-004); no measurable loss of sending throughput (SC-006)

**Constraints**: policy byte-identical while the switch is off (FR-007a); no secrets recorded or shown (FR-005); no extra write per message (FR-007); files under 800 lines, and `policy.lua.jinja` is already over that, so new template text goes into an include

**Scale/Scope**: millions of mail records; about 14 backend and 7 frontend tasks

## Constitution Check

- **I Parity**: additive; the Go version has no such page. Pass.
- **II Rust safety**: no unsafe; the investigation is assembled by pure functions over a row, its events and the configuration. Pass.
- **III Test-first**: every task starts with its test. Pass.
- **IV REST**: one new resource under `/messages`, see [contracts/investigation-api.md](contracts/investigation-api.md). Pass.
- **V Policy generation**: one optional template part, lint-gated, behind policy format 7; default render unchanged. Pass.
- **VI Small modules**: `message_facts.rs` and `investigation.rs` in core, one handler file, one include for the template part, the page split into four part components. Pass.
- **VII Observability**: this feature is observability; the setting change is audited like every global setting. Pass.
- **VIII Security**: `mail:read`; names only, never secrets; links to other pages are offered by the permission of those pages. Pass.

Re-checked after design: no violations.

## Design

**Facts ride on the log record** ([research R1, R2](research.md)). With the switch on, the policy
sets `iris_via`, `iris_auth`, `iris_group` and `iris_dkim` on the message and lists them in
`log_parameters.meta`. The log worker reads them, together with fields the record already has
(`peer_address`, `created`, `source_address`, `nodeid`), from whichever record of a message it
stores first, and writes them into the new columns of that message's row. Values that describe the
last attempt (`source_address`, `response_code`) are updated by later records.

**The past stays the past** (FR-004, FR-012). Columns hold text of that moment. The page compares a
recorded name with the current configuration only to add "no longer exists" or "changed since";
it never substitutes a current value. Null means "not recorded" and is shown as such.

**Configuration version** ([R3](research.md)). When a node has applied a version it adds a row to
`node_config_versions`. The log worker resolves `(node, created)` to a version through a small
in-memory copy of that table, refreshed like the settings.

**Attempts** come from the existing message events when "record message details" is on; otherwise
the page shows result, attempt count and last answer, and says attempts were not recorded
(FR-011). This feature does not touch that setting.

**Search** ([R6, R8](research.md)). `MessageQuery` gains the new filters as typed options,
validated in `checked()`. They are plain conditions on indexed columns of the table Message Search
already reads. `GET /messages/filters` gives the known values for the choosing filters.

**One detail view.** The investigation page replaces the present timeline view of Message Search;
Mail Logs rows and search results link to it. The timeline endpoint stays for API clients.

**Switch and format** ([R7](research.md)). `record_message_facts` in Global Settings, default off,
applies with Apply config, policy format 7 only when on. Changing it restarts KumoMTA on Apply,
which the setting's hint says.

## Risks and open points

- **R4 siblings**: may not be reliably knowable; then user story 4 is dropped, not approximated.
- **R5 injection credential**: depends on how injected mail reaches KumoMTA; verified in T003.
- **Version attribution** is by time and can be one version off during the seconds of an Apply; stated on the page.
- **Restart on switching**: on installations where KumoMTA stops slowly, turning this on costs one slow restart per node.

## Project Structure

### Documentation (this feature)

```text
specs/041-message-investigation/
├── spec.md, plan.md, research.md, data-model.md, quickstart.md, tasks.md
├── contracts/investigation-api.md
└── checklists/requirements.md
```

### Source Code (repository root)

```text
crates/iris-core/src/message_facts.rs        facts of a log record; validation
crates/iris-core/src/investigation.rs        the four parts from row + events + configuration
crates/iris-core/src/message_event.rs        MessageQuery: new filters
crates/iris-core/src/logrecord.rs            read the new meta and fields
crates/iris-db/migrations/0047_message_investigation.sql
crates/iris-db/src/repo/ingest.rs            write facts with the row
crates/iris-db/src/repo/messages.rs          filters, filter values, investigation row
crates/iris-db/src/repo/node_config.rs       node_config_versions
crates/iris-policy/src/templates/facts.lua.jinja   the optional template part
crates/iris-api/src/handlers/investigation.rs
frontend/src/pages/operations/Investigation.vue
frontend/src/components/investigation/{Submission,Routing,Authentication,Delivery}Part.vue
frontend/src/pages/operations/Messages.vue   new filters
tests/e2e-behavior/…/message_investigation.rs
docs/message-investigation.md
```

**Structure Decision**: the existing crates; no new crate.

## Complexity Tracking

No constitution violations to justify.
