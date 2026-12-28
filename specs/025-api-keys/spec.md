# Feature Specification: API keys

**Feature Branch**: `025-api-keys`

**Created**: 2026-12-28

**Status**: Draft

**Input**: User description: "API keys: the user can provide an API key; all permissions are inherited from the user itself"

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Use Iris from a script (Priority: P1)

A user makes an API key, copies it once and lets a script use it instead of a login. The script may do what the user may do, and nothing else.

**Why this priority**: Today a script needs the password of a person, and with MFA it cannot log in at all.

**Independent Test**: Make a key, call Iris with it, and compare what is allowed with the user's own login.

**Acceptance Scenarios**:

1. **Given** a signed-in user, **When** they make a key with a name, **Then** the key is shown once and can never be read again.
2. **Given** a key of a user who may only read, **When** it is used to change something, **Then** this is refused as it is for the user.
3. **Given** a key in use, **When** a role is added to or taken from the user, **Then** the next request has the new permissions.
4. **Given** a key in use, **When** its user is disabled, **Then** the next request is refused; after enabling the user it works again.
5. **Given** a user with MFA, **When** a script uses their key, **Then** no code is asked for.

---

### User Story 2 - Keep the own keys in order (Priority: P1)

A user sees their keys with name, first characters, creation, expiry and last use, and revokes those that are not needed or were leaked.

**Why this priority**: A key that cannot be withdrawn is a danger.

**Independent Test**: Make two keys, use one, revoke it, and check that only the other one works.

**Acceptance Scenarios**:

1. **Given** two keys, **When** one is revoked, **Then** its next request is refused and the other key works.
2. **Given** a key with an expiry, **When** that time has passed, **Then** it is refused and listed as expired.
3. **Given** a key that was used, **When** the user looks at the list, **Then** they see when, to the minute.

---

### User Story 3 - Oversight by administrators (Priority: P2)

Whoever manages users sees the keys of a user and can revoke them. The audit log says which key did something.

**Why this priority**: After an incident or when somebody leaves, others must be able to act.

**Independent Test**: As administrator, list and revoke the key of another user; find its actions in the audit log.

**Acceptance Scenarios**:

1. **Given** a user with a key, **When** an administrator revokes it, **Then** it stops working and the audit log has both persons' part in it.
2. **Given** a change made with a key, **When** somebody reads the audit log, **Then** the entry names the user and the key.
3. **Given** somebody who manages users but is not an owner, **When** they try to revoke the key of an owner, **Then** this is refused.

### Edge Cases

- A leaked key must not be enough to take over the account: with a key one cannot make or revoke own keys, change the own password or change MFA.
- Someone who knows only the password of a user with MFA cannot make a key, nor anything else, before entering the code.
- Two keys of one user with the same name, an empty name, too many keys, an expiry in the past: refused with a clear reason.
- Unknown, expired and revoked keys and those of disabled users all get the same answer.
- A key belongs to its user. It cannot be made for somebody else.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: Every signed-in user MUST be able to make API keys for themselves, with a name and an optional expiry.
- **FR-002**: The key MUST be shown only once, when it is made. Iris MUST NOT store it in a form from which it can be recovered.
- **FR-003**: A request with a key MUST have exactly the permissions that its user has at that moment. A key has no permissions of its own.
- **FR-004**: Revoking or expiry of a key and disabling or removal of its user MUST take effect with the next request, on every node.
- **FR-005**: Users MUST see their keys: name, first characters, creation, expiry and last use.
- **FR-006**: With a key it MUST NOT be possible to manage the own keys, the own password or the own MFA.
- **FR-007**: Whoever may read users MUST be able to see the keys of a user, and whoever may change that user MUST be able to revoke them.
- **FR-008**: Making and revoking keys MUST be audited. An audit entry of an action done with a key MUST name the key.
- **FR-009**: Keys MUST NOT appear in logs, the audit log, or answers other than the one that made them.
- **FR-010**: A login that still waits for the MFA code MUST NOT be accepted for any request but the one that takes the code.
- **FR-011**: A user can have at most 20 keys; names are unique per user.

### Key Entities

- **API key**: belongs to one user; name, first characters, creation, optional expiry, last use.

## Success Criteria *(mandatory)*

- **SC-001**: A user has a working key in less than one minute.
- **SC-002**: 100% of permission checks give the same result with a key as with a fresh login of its user.
- **SC-003**: No request is accepted after a key was revoked or its user disabled.
- **SC-004**: For every audited action done with a key, the key can be named from the audit log alone.

## Assumptions

- A key can do all that its user can. Keys limited to some permissions are not part of this.
- The default expiry offered is 90 days; "never" is possible.
- Changing the password does not revoke keys: they are independent of it and can be revoked one by one.
- A live stream that is already open stays open, as it does for logins; new ones are refused.
- Whoever may manage users can do so with a key too, as this is a permission of the user. A key of an owner is therefore as valuable as the account.
- The credentials of the injection API are something else and do not change.
