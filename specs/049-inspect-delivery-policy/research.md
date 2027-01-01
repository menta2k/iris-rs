# Research — Effective delivery policy lookup

Baseline reviewed at `5fb871f`. Use 043 navigation and 019 simulation. Enrich results with 048 only when available.

## Decision and alternatives

Use the isolated simulator in crates/iris-simulator/src/prelude.lua and policy_of in crates/iris-policy/src/history.rs. A second rule engine or live network trial would introduce divergent results and side effects.

## Evidence and risk

Start with `frontend/src/services/simulator.ts` as the planned boundary. Check existing behavior in `crates/iris-api/tests/contract/simulator.rs`. Seed two retained revisions, one changed TLS policy, a weighted group, a fallback and a header-based rule. Include a role without history or suppression access.

## Validation decision

Bound work to two isolated evaluations per comparison, each using existing simulator limits. New evidence must never alter rendering. A stored blueprint name alone cannot establish that it was applied. A deleted version or unobserved automation rate stays unavailable. Do not mix simulated and historical facts.

Use [the interface contract](contracts/interface.md) for missing data and permission cases. The negative control is the same fixture without the new action. Compare state before and after the operation.
