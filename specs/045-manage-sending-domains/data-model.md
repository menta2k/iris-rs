# Data model — Sending domain management

A domain administrator can start setup once and maintain signing, DNS, routing and reports for that domain.

| Field | Constraints and transitions |
| --- | --- |
| `Domain.name` | Normalize with existing domain validation, preserve display spelling and group multiple selectors. Match full domain names only. |
| `DomainSection.scope` | Domain plus optional selector and authorized section. A global DNS check or report list may omit the domain. Drop late responses after selection changes. |

## Relationship and lifecycle

One domain joins zero or more setup, health, selector and report rows. Preserve the authoritative setup and key lifecycle of each service.

Keep section failures local. Test a domain beyond the first inventory page and do not request unauthorized sources.
