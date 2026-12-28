# Feature Specification: KumoMTA, rspamd and kumo-proxy on every node

**Feature Branch**: `022-mta-check`
**Created**: 2026-12-28
**Status**: Implemented
**Input**: "Self check must show whether KumoMTA is installed and running for each node. How is the generated config loaded into KumoMTA on a default installation? By design Iris should be able to control reload/restart of KumoMTA. The status must be part of the dashboard too; the same applies to rspamd and kumo-proxy."

## Findings

On a default installation (KumoMTA 2026.12.14 and Iris 0.6.0 as packages) nothing connects the two:

- `kumomta.service` loads `/opt/kumomta/etc/policy/init.lua` from the package, which does not mention Iris.
- `iris.service` has `ProtectSystem=strict` and another user, so Apply ends with "Read-only file system".
- `systemctl restart kumomta` needs rights that the user `iris` does not have.
- Keys are written as `0600` of `iris`; the user `kumod` cannot read them.
- KumoMTA gets SMTP AUTH passwords as variables, which nobody hands over.

## User Stories

### US1 - See for every node whether its programs work (P1)

1. **Given** a node without KumoMTA, or where it is off, does not answer or loads another policy, **Then** Self Test and the dashboard fail for that node, and say which and what to do.
2. **Given** Iris cannot write the policy or restart KumoMTA, **Then** they say so.
3. **Given** rspamd does not answer, **Then** it fails if an inbound route wants a spam check, else it is a warning. The policy lets mail pass unchecked, so nothing else shows it.
4. **Given** a node that has not reported for 3 minutes, **Then** it is unknown, not good.
5. **Given** a cluster, **Then** the dashboard shows the kumo-proxy of a node as the other nodes find it (spec 021).

### US2 - Connect KumoMTA with one command (P1)

1. **Given** a fresh installation, **When** `sudo iris kumomta install` runs, **Then** KumoMTA works as before until the first Apply, and as configured in Iris after it.
2. **Given** it runs again, **Then** it changes nothing and restarts nothing.
3. **Given** a changed `init.lua`, **Then** it refuses without `--replace`, and keeps the file.
4. **Given** `uninstall`, **Then** the earlier policy works again.

### US3 - Iris controls KumoMTA (P1)

1. **Given** changed listeners, **When** Apply runs, **Then** KumoMTA restarts, without root rights for Iris.
2. **Given** only a changed password, **Then** Apply restarts it as well; in a cluster one node at a time.

## Decisions

- **Restart through a socket of systemd** that starts one fixed command. Against polkit: its rules differ between distributions, and a rule for a unit also needs its verb. Against sudo: `NoNewPrivileges`.
- **A loader in `init.lua`**, not another `--policy`: before the first Apply there is no generated file, and KumoMTA would not start.
- **Root follows no symbolic links** below `/opt/kumomta/etc`, which belongs to `kumod`, and changes only folders directly below it.
- **The loader reads the passwords**, as `kumod`. Against `EnvironmentFile=` with a file that Iris can write: older packages start KumoMTA as root, so `LD_PRELOAD` there would make Iris root.
- **Keys `0640` only in folders with setgid** that not everybody can write to.
- KumoMTA has outdated passwords if their file is newer than its process: nothing to store, and a failed restart is repeated.

## Out of scope

Installing the packages `kumomta` and `rspamd`; an alert of its own (*Node not seen* covers a KumoMTA that does not answer).
