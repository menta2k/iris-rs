# Quickstart: checking Advanced Message Investigation

Needs the single-node trial stack with real KumoMTA and a receiving test server that can defer.

1. Switch on "Record how messages were handled" in Global Settings, Apply config (KumoMTA restarts).
2. Send one message with an SMTP login so that a named rule matches; make the receiver defer twice, then accept.
3. Open the message from Mail Logs: Submission shows the login and listener; Routing shows rule, group, VMTA, sending IP and a version number; Authentication shows the signing domain and selector; Delivery shows three attempts (with "record message details" on) or the result with "attempts were not recorded" (off).
4. Change the rule's group and the VMTA's address, Apply, send a second message. The first page still shows the old values and the older version; the second the new ones.
5. Search by the id from the SMTP answer, by login, by sending IP with `4xx`, by "at least 2 attempts", by the older version number: each returns the expected messages.
6. Switch the setting off and Apply: the rendered policy equals the one from before step 1.

Automated: `cargo test --workspace`, the frontend tests, and the scenario `message-investigation` in `tests/e2e-behavior`.
