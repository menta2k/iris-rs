# Quickstart: Allowed From Domains (Submission Guardrail)

Runnable validation of the feature end to end. References the spec's acceptance scenarios and
success criteria; implementation details live in `data-model.md`, `contracts/`, and `research.md`.

## Prerequisites

- Workspace builds green: `cargo build --workspace`.
- Postgres available for integration/contract tests (as used by the existing outbound contract
  tests). Frontend: nvm node v26.13.1 (`npm` default is Windows npm — do not use it).
- For the behavioral check: the `tests/e2e-behavior` harness with a real kumod node (the same stack
  spec 005 uses).

## 1. Unit — domain validation & render gate (fast, no infra)

```bash
cargo test -p iris-api  listener_allowed_from           # ListenerBody::validate() domain rules
cargo test -p iris-policy                                 # golden + determinism + node_render
```

Expected:
- Valid domains accepted and lower-cased; `"cars .bg"`, `"a@b.com"`, `""` rejected.
- **Byte-identical default**: a snapshot with no guarded listener renders identically to the
  pre-feature golden (SC-003). Add the field to the golden fixture with `allowed_from_domains: []`.
- A snapshot with a guarded submission listener renders the `IRIS_ALLOWED_FROM` table + guard block,
  stably and identically regardless of input ordering (FR-011).

## 2. Integration — DB round-trip

```bash
cargo test -p iris-db  listeners                          # create/list/update incl. new column
```

Expected: `allowed_from_domains` persists and reads back as a sorted, lower-cased `Vec<String>`;
existing rows default to `[]`.

## 3. Contract — listener API

```bash
cargo test -p iris-api --test contract  outbound
```

Expected (per `contracts/listener-api.md`):
- Submission listener with `["example.com"]` → created; GET returns it.
- Malformed entry → 400, nothing persisted.
- Non-empty list on `inbound-mx` → 400.
- Field omitted → `[]`, rendered policy unchanged.

## 4. Behavioral — real kumod enforces it (the acceptance proof)

Scenario in `tests/e2e-behavior` (new): configure one submission listener (auth required) with
`allowed_from_domains = ["example.com"]`, apply + reload, then submit **authenticated**:

| Step | Input | Expected |
|---|---|---|
| Allowed | `From: no-replay@example.com` | accepted (2xx), delivered/relayed as today (US1 #1) |
| Typo | `From: no-replay@example.org` | rejected `550 5.7.1` sender domain not permitted (US1 #2) |
| Second allowed domain | `From: team@example.net` (list `example.com, example.net`) | accepted (US1 #3) |
| Unparseable From | authenticated submission, malformed/missing `From:` | rejected `550 5.7.1` (FR-007) |
| Exempt — inbound | same `From: ...@example.org` received on an inbound-MX listener | not rejected by the guardrail (US3 #3) |
| Exempt — bounce | null sender `<>` | never rejected (SC-006, FR-004) |

**Attribution check (R1)**: confirm against the live node whether `received_via` for a `0.0.0.0`
bind reports `0.0.0.0:587` or a resolved IP; if the latter, the renderer keys the lookup by port.
This scenario is the empirical decision point.

## 5. Frontend

```bash
cd frontend && npm run test && npm run build && npm run lint
```

Expected: the listener editor shows an "Allowed From domains" field **only** for `kind ==
"submission"` (via `showWhen`); saving an invalid domain surfaces a validation error; the field
round-trips through the API client type.

## Success criteria mapping

- SC-001 / SC-002 → step 4 (reject disallowed, accept allowed).
- SC-003 → step 1 byte-identical golden + step 3 omitted-field case.
- SC-004 → apply/reload in step 4 (no restart).
- SC-005 → steps 1 & 3 validation.
- SC-006 → step 4 bounce/exempt rows.

## Known limitation to confirm during implementation

If kumod's `msg:from_header()` exposes only the primary author address, v1 validates that primary
domain; multi-address `From:` handling (all domains must be allowed) is verified against the live
`from_header()` shape in step 4 and documented here if narrowed.
