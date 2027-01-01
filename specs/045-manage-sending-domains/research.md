# Research — Sending domain management

Baseline reviewed at `5fb871f`. Use 043 navigation and 038 domain setup.

## Decision and alternatives

DomainHealth currently owns rotation while Onboardings starts setup and DomainCheck handles arbitrary names. Join existing authorized inventories by exact normalized domain. A wizard-only inventory would hide legacy domains.

## Evidence and risk

Start with `frontend/src/services/domainInventory.ts` as the planned boundary. Check existing behavior in `crates/iris-api/tests/contract/onboarding.rs`. Seed one partial setup, one key-only domain, two selectors on one active domain and DMARC reports for two domains. Give a second operator report access only.

## Validation decision

Keep section failures local. Test a domain beyond the first inventory page and do not request unauthorized sources. Report data may be unavailable to a DKIM operator. A reports-only user retains the all-domain report list. Partial loading must show an unavailable source instead of suggesting a missing key.

Use [the interface contract](contracts/interface.md) for missing data and permission cases. The negative control is the same fixture without the new action. Compare state before and after the operation.
