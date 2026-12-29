# Feature Specification: Names of routing rules, and which rule a message matched

**Branch**: `029-routing-rule-names` | **Created**: 2026-12-29 | **Status**: Draft

**Input**: "the routing rules should have a name and this is important for the observability to know
each mail which routing rule is matched. It is important to be shown in mail-logs and in the details
of the log. Even is good to have such a statistics in the dashboard"

## User stories

**US1 (P1)**: An operator gives each routing rule a name, and sees in Mail Logs, in the details of a
record and in the history of a message which rule chose its way.

1. Given a named rule, when a message matches it, then its records show that name.
2. Given rules, when a message matches none, then its records say so. This differs from records of
   which nothing is known, such as those from before this feature.
3. Given Mail Logs, then they can be filtered by a rule, and by "no rule matched".

**US2 (P2)**: The dashboard shows for the selected time how much mail each rule handled, and how much
of it was delivered, bounced and deferred. A click leads to the mail in question.

## Requirements

- **FR-001**: A rule has a name of up to 100 characters that no other rule has, whatever the case.
- **FR-002**: Rules without a name keep working. A name is made from what they match and where they
  send. Clients that do not know the name leave it as it is.
- **FR-003**: The name is stored with the record as it was then. Renaming or deleting a rule does not
  change what is recorded.
- **FR-004**: Without rules, the generated policy stays byte-identical.
- **FR-005**: The statistics are counted by the hour, like the others, so the dashboard does not read
  all mail.
- **FR-006**: Restoring a version from before does not remove the names.
- **FR-007**: The simulator names the rule.

## Success criteria

- **SC-001**: With real KumoMTA, messages for two rules and one for none show up in Mail Logs and in
  the statistics with the right names.
