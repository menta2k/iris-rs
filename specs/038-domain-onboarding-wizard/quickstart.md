# Quickstart: checking the wizard end to end

Needs the three-node trial stack with real KumoMTA and a test DNS server (as used for spec 037), plus a sink mail server.

1. `POST /onboardings {"domain":"new.test"}` → a DKIM key exists; `steps` show `dkim` done, `verify` missing.
2. Publish the DKIM record wrong, check → "published key differs"; publish it right and an SPF record without the group's IP → SPF names the IP; fix → `verify` done.
3. No DMARC record → `dmarc` is `warning`, activation not blocked by it.
4. Choose a group → a rule `sender_domain = new.test` exists, off; `simulate` → accepted, that group, signed for `new.test`.
5. `test` before Apply config → 409. Apply config on all nodes, `test` → within a minute `delivery` done: delivered, the group's IP, `signed_by: new.test`.
6. Mail from `someone@new.test` submitted by a client before activation does **not** go to the group (the rule is off).
7. `activate` with DKIM record removed → 409 naming `verify`. Restore, activate → rule on, listener's Allowed From has the domain; after Apply config client mail goes to the group.
8. A second onboarding in progress and none: the policy of an installation without onboardings is byte-identical to before (golden test).
9. Abandon another onboarding → only its rule and its generated key are offered for removal.

Unit and contract tests: `cargo test -p iris-core onboarding`, `cargo test --workspace -- onboarding`; frontend `npx vitest run onboarding`.
