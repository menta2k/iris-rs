# Interface contract — Task navigation and contextual links

## Entry and authorization

Use the inventory as the compatibility contract. Keep /login public. Deep links select the owning tab, retain child parameters and handle Back without redirect loops. The first permitted tab is the default only for a new parent URL. Use links with aria-current, visible focus and a scrollable mobile tab strip. See the [complete navigation inventory](navigation.md).

## Observable behavior

- **Find every existing page** — Preserve existing paths, query parameters, fragments and nested detail links on refresh. Expose only permitted tabs and avoid loading inaccessible or inactive views.
- **Follow an entity and return** — Show breadcrumbs, retain compatible filters, page, order, scroll and focus on Back, and protect unsaved edits. Clear transient context on logout or role loss.

## Failure and recovery

A deleted identity, ambiguous historical name or expired version must never open a different current object. A group with zero visible tabs disappears.

Verify route ownership and permission combinations against [navigation.md](navigation.md). Avoid fetching every tab to construct counts.

Keep current server authorization and documented error codes. Avoid secret values in URLs, responses, diagnostics and audit. Preserve independent access to existing operations. Preserve existing HTTP contracts and route parameters.
