# Quickstart: validating configuration history

## Automated

```sh
cargo test -p iris-policy -p iris-db -p iris-api -- --nocapture   # no "skipping" lines
```

## Manual

1. **Reviewed apply (SC-001)**: open KumoMTA Config in two browsers. Change a VMTA in one. Apply in the other: refused, with the new preview. Repeat, changing only a listener's Scope.
2. **History**: apply three changes with notes. Three versions, correct authors and summaries.
3. **Compare**: compare the first and last. Field changes are readable and the policy difference matches.
4. **Restore (SC-003, SC-004)**: restore the first version, review, apply. The new version says "restored from" and its policy equals the first.
5. **Obstacle**: delete a DKIM domain used by an old version, in the database, because Iris has no delete for it. Its restore is refused and names the domain.
6. **New entries**: a VMTA added after the version is disabled, not deleted.
7. **Cluster**: change one node's listener. The preview marks only that node, needing a restart.
8. **Failure**: with Postgres stopped, Apply fails and no version is added.
