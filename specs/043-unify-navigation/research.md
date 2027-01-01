# Research — Task navigation and contextual links

Baseline reviewed at `5fb871f`. Start here. Keep existing pages working behind the new navigation until each consolidation ships.

## Decision and alternatives

NavSidebar.vue currently matches only titles. Use existing route records as tab destinations with a shared typed registry. Replacing URLs wholesale risks bookmarks and query loss.

## Evidence and risk

Start with `frontend/src/router/navigation.ts` as the planned boundary. Check existing behavior in `crates/iris-api/tests/contract/admin_access.rs`. Use an owner, mail-only, settings-only and signed-in account without resource permissions. Seed a paged result, a removed object, and an incident with a retained version.

## Validation decision

Verify route ownership and permission combinations against [navigation.md](contracts/navigation.md). Avoid fetching every tab to construct counts. A deleted identity, ambiguous historical name or expired version must never open a different current object. A group with zero visible tabs disappears.

Use [the interface contract](contracts/interface.md) for missing data and permission cases. The negative control is the same fixture without the new action. Compare state before and after the operation.
