# Research — Bounce classification and suppression decisions

Baseline reviewed at `5fb871f`. Use 043 navigation and 037 suppression causes.

## Decision and alternatives

Both BounceRules.vue and SuppressionCauses.vue call testBounceRules. Use the existing evaluator once and preserve assigned_by as well as rule. A separate client classifier would drift from production.

## Evidence and risk

Start with `frontend/src/services/bounceRules.ts` as the planned boundary. Check existing behavior in `crates/iris-api/tests/contract/bounce_rules.rs`. Use synthetic 452 mailbox full, 550 unknown recipient and sender-policy replies. Supply two recorded answers where a draft pattern changes only one. Include a mail-only and a suppression-only operator.

## Validation decision

Bound previews to 100 records. A preview uses the same classifier with an in-memory draft. No per-recipient suppression mutation or persisted draft. An absent threshold, incomplete address history or unavailable cause is shown explicitly. Sender or infrastructure faults must retain existing recipient protection. Test input stays out of URLs and logs.

Use [the interface contract](contracts/interface.md) for missing data and permission cases. The negative control is the same fixture without the new action. Compare state before and after the operation.
