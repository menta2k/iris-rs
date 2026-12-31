# Research: Sending Domain Onboarding Wizard

## R1 What exists and is reused

- **DKIM**: `dkim_domains` with generation or import (`handlers/domains.rs` start/switch/end, spec 018). Decision: the wizard calls the same code to make a key. Alternative (own key handling): rejected, duplicates secret handling.
- **DNS checks**: `iris-core/domain_health.rs` returns per check (`dkim`, `spf`, `dmarc`, `mx`) status, detail, advice and the expected record; `POST /domains/:domain/check` runs it now. Decision: reuse; add to SPF the comparison with the IPs of one group.
- **Bounce domain**: `global_settings.bounce_domain` and `handlers/return_address.rs` (the records it needs, spec 026). Decision: show and link; setting it needs `settings:write`.
- **Simulator**: `iris-simulator` + `handlers/simulator.rs::run` on any snapshot. Decision: run it on a copy with the rule on.
- **Sending**: the probe worker's `submit` (text message + injection credential). Decision: extract the sending part into a function both use.

## R2 Routing by sender domain

Rules match recipient domain, recipient address, sender IP or a header (mail class). None matches the From domain. Decision: new match type `sender_domain` using `msg:from_header().domain`. Alternatives: (a) header rule on `From` — header rules compare a whole value, not a domain; (b) tell the operator to set `X-Mail-Class` in their application — pushes the work to the sender and is what the wizard should spare.

## R3 A test before the rule is on

Decision: a per-onboarding random token in a header, honoured only for the domain and only while the onboarding is in progress. Alternatives: (a) switch the rule on for the test — then real mail follows it, against "nothing live before Activate"; (b) send the test outside KumoMTA — proves nothing about the policy.

## R4 Knowing that the test left signed

To check at implementation start: whether KumoMTA's `Delivery` log record carries the DKIM signature domains. If it does: read them. If not: log the `DKIM-Signature` header's `d=` and `s=` for onboarding tests only through `log_record` meta (`iris_dkim`), set in the signing block. Either way the wizard shows selector and domain. The outcome is recorded here before T009.

## R5 Policy format

`sender_domain` rules and test routes are not understood by older nodes. Decision: format 6, gated on use, as formats 4 and 5 were. Consequence for the release notes: in a cluster, update all nodes before the first onboarding reaches the group step.

## R6 What "active" changes

Decision: rule on + Allowed From lists + state. Not: enabling the DKIM key (it must sign the test before) and not a new "domain enabled" switch (a second truth beside the DKIM domain). Where no listener restricts From domains Iris cannot hold back real mail of the domain before activation; the spec says so.


## Decided during implementation

- **R4 settled (T002)**: the mail log has no signing domain and no Message-ID column. "Signed" is taken from the simulation of the same configuration; reading it from the delivered message (T018) was not built. The page and the guide say so and tell the operator to look at the received header.
- **Simulation**: runs the saved (pending) policy with the wizard's test message, not a copy of the snapshot with the rule on. It is the route the real test takes, and needs no second way to render a policy.
- **SPF against the group's IPs (T010)**: not built. The existing domain check already tests SPF against every enabled VMTA IP, which is stricter.
- **Template include (T001)**: not done; the routing lines were added in place. The template is over the 800-line guideline and should be split in its own change.
- **A domain without DNS records is accepted at start**: a new sending subdomain has none before step 3.
- **A new DKIM key for a domain that has one** stays on Domain Health (existing replacement flow); the wizard links there.
- **Live scenario (T023)**: run as a one-node trial against real KumoMTA, not added to `tests/e2e-behavior`: setup, DNS, group, refused before Apply config, test delivered through the group's VMTA without the token header and with a DKIM signature that verifies, ordinary mail of the domain still refused before activation, activation, mail routed by the rule afterwards, other mail unchanged.
- **The token**: the policy holds only its SHA-256 (`kumo.digest.sha256`), so previews, versions and cluster copies never have it. The test message passes the Allowed From list of its listener, which gets the domain only at activation.
- **The wizard's rule gets the first priority**: the test is routed before all rules, so the rule must be too, or the test would prove a route real mail does not take.
- **Tests carry the group they were sent through**; a test of another group, or of an earlier try that was abandoned, does not count.
