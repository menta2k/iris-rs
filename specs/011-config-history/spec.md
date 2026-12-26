# Feature Specification: Configuration history, comparison and restore

**Feature Branch**: `011-config-history`

**Created**: 2026-12-26

**Status**: Draft

**Input**: Functional review of iris-rs, section 3.5 ("Configuration versioning and rollback"), verified against the code on 2026-12-26.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Apply exactly what was reviewed (Priority: P1)

An administrator reviews the preview and presses Apply. If a colleague changed something in between, Iris stops and shows the new preview.

**Why this priority**: Today Apply uses whatever is saved at that moment, so one administrator can put another's unfinished change into production without seeing it.

**Independent Test**: Open the preview in two sessions, change something in one, and apply in the other: it must be refused.

**Acceptance Scenarios**:

1. **Given** a preview, **When** nothing changed and Apply is pressed, **Then** exactly that configuration is applied.
2. **Given** a preview, **When** someone changed the configuration since, **Then** Apply is refused, nothing changes, and the new preview is offered.
3. **Given** the only change is which node a listener or address belongs to, **When** Apply is pressed on an old preview, **Then** it is refused too.

---

### User Story 2 - See what was applied, when and by whom (Priority: P1)

An operator investigating a problem opens the history and compares versions.

**Why this priority**: Only the latest configuration is kept, so "what changed?" cannot be answered, and restore depends on it.

**Independent Test**: Apply three changes and see three versions with authors, notes and correct differences.

**Acceptance Scenarios**:

1. **Given** an apply succeeds, **When** the history is opened, **Then** a new version shows its number, time, author, note and a short summary of changes.
2. **Given** two versions, **When** they are compared, **Then** the differences are listed in plain terms ("VMTA mta-1: owner node iris-1 → iris-2"), with the generated policy difference available.
3. **Given** unapplied changes, **When** the preview is opened, **Then** the same comparison is shown against the active version, and whether a reload or restart is needed.
4. **Given** an apply fails, **When** the history is opened, **Then** no version was added.

---

### User Story 3 - Go back to an earlier configuration (Priority: P2)

After a bad change, an operator restores an earlier version, reviews the result and applies it.

**Why this priority**: It is the fastest way to recover, but needs the first two stories to be safe.

**Independent Test**: Apply a change, restore the previous version, apply it, and confirm the generated policy equals the earlier one.

**Acceptance Scenarios**:

1. **Given** an earlier version, **When** Restore is chosen, **Then** Iris lists what will change and what cannot be restored, before changing anything.
2. **Given** the operator confirms, **When** the restore completes, **Then** the saved configuration matches that version and is waiting to be applied, and mail flow has not changed yet.
3. **Given** a restored configuration is applied, **When** the history is opened, **Then** a new version says which one it was restored from.
4. **Given** the version needs a signing key or node that no longer exists, **When** Restore is chosen, **Then** it is refused with the exact list.
5. **Given** entries were created after that version, **When** it is restored, **Then** they are disabled, not deleted.

---

### User Story 4 - See the effect per node (Priority: P3)

An operator sees which nodes a change affects and whether each needs a reload or restart.

**Why this priority**: Useful in clusters, but not required for safety.

**Independent Test**: Change a listener for one node and confirm only that node is shown as affected, with a restart.

**Acceptance Scenarios**:

1. **Given** a change to one node's listener, **When** the preview is opened, **Then** only that node is marked as changed, needing a restart.
2. **Given** a version was applied, **When** its details are opened, **Then** each node shows whether it has adopted it.

### Edge Cases

- Two administrators apply at the same moment.
- Applying with no changes.
- Leadership changes during an apply.
- A version written by an older or newer Iris release.
- A restore while someone else is editing.
- The first apply after the upgrade, when no history exists.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Apply MUST accept the identity of the reviewed configuration and MUST refuse, changing nothing, if the current one differs.
- **FR-002**: That identity MUST change for any difference that affects any node, including node assignment.
- **FR-003**: The web interface MUST always apply with the reviewed identity.
- **FR-004**: Every successful apply of a changed configuration MUST add exactly one version, saved together with the active configuration. Re-applying an unchanged one adds none.
- **FR-005**: A version MUST record number, time, author, optional note, content, and the version it was restored from, if any. Versions MUST NOT be editable.
- **FR-006**: Operators MUST be able to compare any two versions, and any version with the unapplied configuration, by entry and field and as generated policy.
- **FR-007**: The preview MUST show whether a reload or restart is needed, and for clusters, for which nodes.
- **FR-008**: Restore MUST first show the changes and any obstacles, and MUST be refused if there are obstacles.
- **FR-009**: Restore MUST change all entries or none, MUST NOT change mail flow until applied, and MUST disable entries that did not exist in the version.
- **FR-010**: Versions and comparisons MUST NOT contain passwords, private keys or signing secrets.
- **FR-011**: Settings from a node's configuration file MUST appear in comparisons but be marked as not restorable.
- **FR-012**: Viewing history MUST need the permission for viewing configuration; restoring MUST need every permission required to edit what it changes.
- **FR-013**: Restores and refused applies MUST be audited.
- **FR-014**: The latest 200 versions and the active one MUST be kept; older ones are removed.
- **FR-015**: The generated policy MUST remain byte-identical for an unchanged configuration.

### Key Entities

- **Configuration version**: number, time, author, note, content, policy, restored-from.
- **Reviewed identity**: a fingerprint of the exact configuration on screen.
- **Difference**: entry type, name, field, old and new value.
- **Restore plan**: changes, disabled entries, obstacles, non-restorable settings.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: In concurrent tests, 0 applies include a change the administrator did not see.
- **SC-002**: An operator can say what changed in the last apply within 30 seconds.
- **SC-003**: An operator can return to the previous configuration in under 2 minutes.
- **SC-004**: A restored and applied version produces the same policy as the original, byte for byte, in 100% of tests where no file-based setting changed.
- **SC-005**: No secret is found in any stored version in an automated scan.

## Assumptions

- Restore prepares the change and the operator applies it as usual. This keeps one path to production and uses the same review.
- History starts with the configuration active at upgrade. Earlier ones cannot be recovered.
- Covered: listeners, VMTAs, groups, routing rules, TLS policies, inbound routes, and which signing keys are used. Warm-up schedules, users and mailboxes are not part of the applied configuration.
- Deleted signing keys and passwords cannot be restored, because versions do not contain them.
- Node-by-node rollout belongs to spec 017.
