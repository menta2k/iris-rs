# Implementation Plan: Sending Domain Onboarding Wizard

**Branch**: `038-domain-onboarding-wizard` | **Date**: 2026-12-30 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `/specs/038-domain-onboarding-wizard/spec.md`

## Summary

One new page leads an operator through twelve steps for a domain. Almost every step is a view on
something Iris already has; the wizard adds only: a small record per domain (choices, what it
created, state), a function that computes the state of all steps from the live configuration, a
routing rule kind "From domain", a way to send one test message through a chosen group before the
rule is on, and the activation.

## Technical Context

**Language/Version**: Rust (workspace toolchain), TypeScript + Vue 3

**Primary Dependencies**: axum, sqlx, minijinja (policy template), hickory resolver via the existing domain-health code; no new crates

**Storage**: PostgreSQL: one new table `domain_onboardings`, one new table `onboarding_tests`; migration `0045_domain_onboarding.sql`

**Testing**: cargo test (unit, PG contract tests, policy render + simulator tests), vitest, one live scenario in `tests/e2e-behavior`

**Target Platform**: Linux server; single node and cluster

**Project Type**: web service + web frontend

**Performance Goals**: the state of all steps within 10 s (SC-004); DNS lookups run concurrently with the existing 5 s limit each

**Constraints**: policy byte-identical while unused (FR-022); no secrets in the record or audit (FR-023); files under 800 lines

**Scale/Scope**: tens of domains; about 12 backend tasks and 6 frontend tasks

## Constitution Check

- **I Parity**: additive; the Go version has no wizard. Pass.
- **II Rust safety**: no unsafe; step state is a pure function over inputs. Pass.
- **III Test-first**: every task below starts with its test. Pass.
- **IV REST**: resource `/onboardings`, see [contracts/onboarding-api.md](contracts/onboarding-api.md). Pass.
- **V Policy generation**: two optional template parts, both lint-gated and simulated; format gate 6. Pass.
- **VI Small modules**: `onboarding.rs` (core), `onboarding_steps.rs` (core), one handler file, one repo file, the page split into step components. Pass.
- **VII Audit**: start, activate, abandon and every object the wizard creates are audited. Pass.
- **VIII Security**: per-step permissions are those of the underlying objects; the test token is random and not a credential; test sending is rate limited. Pass.

Re-checked after design: no violations.

## Design

**Record, not state machine.** `domain_onboardings` stores choices and what the wizard created.
The status of each step is computed on every read by `steps(inputs) -> [StepState; 12]` in
`iris-core`, a pure function over: the DKIM domain, the fresh domain-health result, the bounce
domain and its records, the group and its IPs, the routing rules, the listeners, the pending-changes
flag, a simulation result and the last test with its mail-log fate. This is what makes "resume"
honest (FR-003) and is easy to test table-driven.

**Routing by From domain.** New `match_type = "sender_domain"` on routing rules, value in
`match_recipient`'s sibling column `match_sender_domain` (new, nullable). Rendered like the other
kinds, comparing `msg:from_header().domain` (the same source spec 007 uses), lower-cased. Shown and
editable on the Routing page as any rule (FR-021).

**Test before activation.** While an onboarding has a group and is not active, the snapshot carries
`onboarding_tests: [{token, pool, domain}]`. The template renders, before the routing rules: a
message that Iris itself injected (`iris_received` unset is not enough; it must carry header
`X-Iris-Onboarding: <token>` and a From of that domain) gets that pool and the header is removed.
The token is 128 random bits per onboarding, not a credential: it only chooses a group for mail
that is already authenticated. Absent when no onboarding is in progress, so the policy is unchanged
(FR-022).

**Policy format 6** when the snapshot contains a `sender_domain` rule or an onboarding test route;
otherwise the format a snapshot needed before. Same gate as formats 4 and 5.

**Sending the test** reuses what the inbox-placement probes use (`text_message`, the injection
credential, HTTP injection on the local node). The message id is stored in `onboarding_tests`; its
fate is read from `mail_records`/`mail_events` by id, which also gives IP, answer and cause.
"Signed" is read from the mail log's DKIM information if present, else from the simulation; see
research R4.

**Simulation** runs the existing simulator on a snapshot in which the wizard's rule is switched on
(a copy; nothing is saved), with a message `From: test@<domain>` to the test address.

**Activation** in one transaction: rule `enabled = true`, domain appended to
`allowed_from_domains` of the chosen listeners that have a non-empty list, onboarding `active`.
Then the normal pending-changes flow; the wizard shows the Apply config button it already has.

**Frontend.** Page `/domain-safety/onboarding` (list) and `/domain-safety/onboarding/:domain`
(wizard): a vertical stepper with the twelve steps, each a small component that shows status,
what is missing and its one action. DNS records reuse the record table of Domain Health.

## Project Structure

### Documentation (this feature)

```text
specs/038-domain-onboarding-wizard/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/onboarding-api.md
├── checklists/requirements.md
└── tasks.md
```

### Source Code (repository root)

```text
crates/iris-core/src/onboarding.rs            # record, choices, validation of the domain
crates/iris-core/src/onboarding_steps.rs      # steps(inputs) -> 12 step states
crates/iris-core/src/entity.rs, snapshot.rs   # sender_domain rule, onboarding_tests, format 6
crates/iris-db/migrations/0045_domain_onboarding.sql
crates/iris-db/src/repo/onboarding.rs
crates/iris-db/src/repo/config_catalog.rs     # test routes into the snapshot
crates/iris-policy/src/templates/policy.lua.jinja  (+ split: see Complexity Tracking)
crates/iris-api/src/handlers/onboarding.rs, onboarding_test.rs
crates/iris-api/src/routes.rs
frontend/src/services/onboarding.ts
frontend/src/pages/domain-safety/Onboardings.vue, Onboarding.vue
frontend/src/components/onboarding/Step*.vue
tests/e2e-behavior/…/domain-onboarding scenario
docs/domain-onboarding.md, docs/release-notes.md
```

**Structure Decision**: the existing crates; no new crate. The wizard is orchestration over
existing repositories, so it lives in `iris-core` (pure logic) and `iris-api` (handlers).

## Complexity Tracking

| Violation | Why Needed | Simpler Alternative Rejected Because |
|-----------|------------|--------------------------------------|
| `policy.lua.jinja` is already 859 lines (limit 800) and gets two more parts | the routing parts belong together in the template | first task moves the routing block into an include `templates/routing.lua.jinja`, which brings both files under the limit |
