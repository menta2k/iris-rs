# Implementation Plan: LMTP delivery for inbound routes

**Branch**: `042-lmtp-inbound-delivery` | **Date**: 2026-12-31 | **Spec**: [spec.md](spec.md)
**Input**: Feature specification from `specs/042-lmtp-inbound-delivery/spec.md`

## Summary

An inbound route gets a fourth delivery method, `lmtp`, whose destination is `host:port` of a mailbox server (Dovecot). The generated policy sends the route's mail to its own queue, as `forward` does, and tells KumoMTA to speak LMTP on the path of that queue, without TLS, directly from the node (no sending IP, no proxy). KumoMTA keeps one message per recipient, so each recipient has its own LMTP answer, retry and log record without extra work. The UI adds the method to the route form, a "Test connection" button, and Self Test checks every enabled LMTP route. With no LMTP route the policy is byte-identical.

## Technical Context

**Language/Version**: Rust (stable, edition 2021); TypeScript 5 / Vue 3 for the frontend
**Primary Dependencies**: axum, sqlx, minijinja (policy template), tokio; KumoMTA 2025.01.23 or newer (`use_lmtp` on the egress path)
**Storage**: PostgreSQL: one new column on `inbound_routes`, a wider check on `kind` (migration 0048)
**Testing**: cargo test (unit, policy render and lint, DB, API contract), vitest; a scripted trial against real KumoMTA and a real Dovecot container
**Target Platform**: Linux servers (deb/rpm packages), KumoMTA on every node
**Project Type**: Web application (Rust workspace + Vue frontend)
**Performance Goals**: no measurable cost for mail that is not on an LMTP route; an LMTP delivery within 5 seconds of acceptance (SC-002)
**Constraints**: policy byte-identical without an LMTP route (FR-013); no new policy format unless a new snapshot field makes older nodes misrender; no secrets involved
**Scale/Scope**: a handful of LMTP routes per installation; one mailbox server per route

## Constitution Check

- **I. Functional parity**: additive; the Go original has no LMTP route, existing kinds are untouched. PASS
- **II. Rust safety**: destination parsed into a typed `host` + `port` at the API boundary; no unsafe. PASS
- **III. Test-first**: render, validation, contract and frontend tests are written before the code (tasks T004–T008, T015, T019, T023). PASS
- **IV. REST API**: same `/inbound-routes` resource, one new kind, one new action `POST /inbound-routes/{id}/test`. PASS
- **V. Deterministic policy**: values go through `lua_str`; the Lua lint gate and a "no LMTP route ⇒ identical" test cover it. PASS
- **VI. Small modules**: the LMTP probe is its own small module; `policy.lua.jinja` is already over 800 lines and grows by about 20, noted under Complexity Tracking.
- **VII. Observability**: deliveries use the existing log records; route changes are audited as today. PASS
- **VIII. Security**: host validated (no control characters, no Lua injection); the test action needs `inbound:write`, has a 10 second limit and connects only to the stored destination of the route (no free target from the request, so no open port scanner). PASS

## Project Structure

### Documentation (this feature)

```text
specs/042-lmtp-inbound-delivery/
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/inbound-routes-lmtp.md
└── tasks.md
```

### Source Code (repository root)

```text
crates/iris-db/migrations/0048_inbound_lmtp.sql        # kind check + lmtp_mailbox column
crates/iris-core/src/entity.rs                         # InboundRoute.lmtp_mailbox
crates/iris-core/src/lmtp.rs                           # LmtpTarget (host, port) parsing; new
crates/iris-db/src/repo/inbound.rs                     # read/write the new column
crates/iris-policy/src/templates/policy.lua.jinja      # queue + egress path for kind lmtp
crates/iris-policy/src/render.rs                       # lmtp_host / lmtp_port filters
crates/iris-policy/tests/inbound_lmtp.rs               # new
crates/iris-api/src/handlers/inbound.rs                # validation, test action
crates/iris-selftest/src/lmtp.rs                       # LHLO probe + Self Test check; new
crates/iris-api/tests/contract/inbound_lmtp.rs         # new
frontend/src/pages/outbound/resources.ts               # route form: kind lmtp, fields
frontend/src/components/ResourceActions.vue            # "Test connection"
frontend/tests/inbound-lmtp.spec.ts                    # new
docs/inbound-lmtp.md, docs/release-notes.md
```

**Structure Decision**: the existing workspace layout; the route stays one entity with a `kind`, no new table.

## Phases

1. **Research on real software (blocking)**: prove with real KumoMTA and Dovecot that `use_lmtp` works for a route's queue, with and without the traffic shaper, and how answers are logged (research.md R1–R4). If R1 fails, stop and report: the fallback (a small delivery helper in Iris) is a different feature size.
2. **Foundation**: migration, entity, target parsing, repository.
3. **US1 + US2**: policy render, API validation, route form; trial of delivered, refused and deferred recipients.
4. **US3**: classification as internal mail, no suppression for own mailboxes, Mail Logs and investigation.
5. **US4**: connection test action and Self Test check.
6. **Polish**: guide, release notes, full checks.

## Complexity Tracking

| Violation | Why Needed | Simpler Alternative Rejected Because |
|-----------|------------|--------------------------------------|
| `policy.lua.jinja` grows further past 800 lines | The route kinds are rendered in one loop that the new kind must join | Splitting the template is a refactor of its own and would risk the byte-identical guarantee in the same change |
