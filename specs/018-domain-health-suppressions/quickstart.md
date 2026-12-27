# Quickstart: Domain health and suppressions

1. Tests as in 012.
2. Bounce a message with `550 5.1.1`; look up the address: suppressed, with that answer.
3. Export, import into an empty list, compare.
4. Add the rule "5.2.2 → suppress after 2", bounce twice: suppressed after the second.
5. **Domain Health**: every DKIM domain with status; publish a wrong key in the test DNS, check: failing.
6. Rotate a key: switch refused, publish, switch, apply; the received mail has the new selector.
