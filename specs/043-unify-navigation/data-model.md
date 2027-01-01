# Data model — Task navigation and contextual links

An operator can find a familiar action under a shorter menu and return to the same working set.

| Field | Constraints and transitions |
| --- | --- |
| `Destination.access` | Existing read permission or signed-in access per leaf. A parent is visible if any child is allowed. Check write permission separately. |
| `ReturnContext.target` | Known internal route plus validated ID or scoped query, scoped to the current session. Discard external targets and clear state on logout. |

## Relationship and lifecycle

One destination may expose several leaves. Each history entry references one permitted leaf and the originating focus target.

Verify route ownership and permission combinations against [navigation.md](contracts/navigation.md). Avoid fetching every tab to construct counts.
