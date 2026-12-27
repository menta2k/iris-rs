# Research: Configuration history

Findings are from the code at `38ba633`.

## D1. Revision

**Decision**: use the existing `publish_checksum(snapshot, rendered_checksum)` as the revision. It covers the shared render plus node scope and owner (added in v0.4.1).

**Gap**: a disabled entry is not rendered, so editing one does not change the revision. That is correct here: it cannot affect any node.

**Peers' proxy endpoints** are not covered: they live in the node registry and apply by themselves since v0.4.1.

## D2. Safe apply

**Finding**: `apply` and `publish` assemble the snapshot themselves and the handler takes no body.

**Decision**: optional `expected_revision` in the body. The service assembles once, compares, and applies *that same snapshot*, so there is no gap between check and use. Mismatch: 409 with code `REVISION_CHANGED` and the current revision.

**Compatibility**: without `expected_revision` the API works as today, with a warning in the audit entry. The web interface always sends it.

**Two applies at once**: both paths take a Postgres advisory lock for the duration of the call.

**Snapshot consistency**: `assemble` runs one query per table, so it can mix states during an edit. It moves into one `REPEATABLE READ` transaction.

## D3. Storing versions

**Decision**: `config_versions`, inserted in the same transaction that updates `config_state`. `config_state` stays the source for reconciling, so nodes are unaffected.

**Standalone**: `apply` installs the policy first and then saves state. It has no snapshot today, so `set` gains one. If installation fails, no version is added. If saving fails after installation, the API returns an error saying the policy is installed but not recorded, and the next apply repairs it.

**No changes**: applying an identical revision re-applies but adds no version. The response says `version_created: false`.

**Size**: about 10 to 200 KB per version; 200 versions is acceptable.

## D4. Comparison

**Decision**: compare snapshots by entry in a new `iris-policy/src/diff.rs`, matched by `id`, then by name. Pure and deterministic. The policy text diff uses the `similar` crate on the server, so every client shows the same result.

**Old formats**: snapshots without `node_scoped` (v0.3.0 and earlier) are compared as they are, with a note. Snapshots with a newer `policy_format` are shown but cannot be restored.

## D5. Restore

**Decision**: write the version's entries back into the catalog tables in one transaction, then use the normal preview and apply.

**Alternative**: publish the old snapshot directly. Rejected: the catalog would still hold the bad configuration, and the next Apply would bring it back.

**Rules**: match by id. Missing: insert with the original id. Different: update. Only in the catalog: disable. Listeners and VMTAs have no delete operation today, so disabling also matches current behavior. Unique names held by newer entries are obstacles.

**DKIM, TLS policies and inbound routes** have no id in the snapshot. They are matched by domain and selector, by domain, and by domain, kind and match type. TLS policies have no enabled flag, so extra ones are removed; a TLS policy holds no secret and is itself in history. The plan lists removals separately.

**Obstacles**: DKIM key missing; node not registered; newer `policy_format`; signed webhook route whose secret is gone; `smtp_auth_users` that no longer exist.

**Race**: the plan returns the revision it was built on. Restore takes it back and refuses if it changed.

**After restore**: `config_restore_pending` keeps the source version. The next apply copies it to `restored_from` only if the revision still equals the restored one.

## D6. Per-node effect

**Decision**: render for every registered node with `render_for_node`, for the active and the pending snapshot, and compare full and init checksums. This moves identity building out of `ConfigReconciler` into `iris-policy` so both use the same code.

## D7. Secrets

`ConfigSnapshot` already excludes keys, passwords and webhook secrets. An inbound webhook URL can contain credentials, so URL user info is masked in comparisons. A test seeds known secrets and searches stored versions.

## Changed during implementation

- The migration is `0026`; spec 010 used `0025`. The types are in `crates/iris-core/src/config_history.rs`.
- **Restore compares a checksum of the whole catalog**, not the revision of D1. Disabled entries do not change the revision, but a restore writes to them.
- **SMTP users are not restored.** A restore must not switch a revoked login back on. A user that a version needs and that no longer exists is an obstacle.
- **Standalone installations get no first version at the upgrade.** They never stored a snapshot, so there is nothing to make one from.
- **Webhook addresses are masked when a version is saved**, not only in comparisons (D7), because they can contain passwords. A restore keeps the current address if only the masked part can differ. Otherwise it is refused with `WEBHOOK_ADDRESS_INCOMPLETE`.
- **Restore also locks the catalog tables** against other edits, for at most 10 seconds.
