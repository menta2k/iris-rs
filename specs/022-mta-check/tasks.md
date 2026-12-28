# Tasks: KumoMTA, rspamd and kumo-proxy on every node

- [X] T001 Types and trait in crates/iris-core/src/node_services.rs
- [X] T002 Migration 0036 and repository, with tests in crates/iris-db/tests/node_services.rs

## US1 See for every node whether its programs work

- [X] T003 [US1] Tests, then crates/iris-mta/src/inspect.rs
- [X] T004 [US1] Job in crates/iris-workers/src/node_services.rs, with tests
- [X] T005 [US1] Contract tests, then `GET /cluster/services` and the Self Test group
- [X] T006 [US1] Services on the dashboard, with tests; looked at with 1280 and 390 pixels

## US2 Connect KumoMTA with one command

- [X] T007 [US2] Tests, then bin/iris/src/kumomta/
- [X] T008 [US2] Run it with the real packages and systemd in a container: install, again, interrupted, uninstall

## US3 Iris controls KumoMTA

- [X] T009 [US3] Restart through the socket, with tests
- [X] T010 [US3] Restart when passwords changed, on one server and in a cluster, with tests
- [X] T011 [US3] Real logins with SMTP AUTH: right, wrong and changed password

## Polish

- [X] T012 Docs: kumomta-config.md, configuration.md, deploy-bare-metal-cluster.md, release notes, roadmap
- [X] T013 Full checks and security review

## Review

Fixed before the merge:

- Passwords were handed over with `EnvironmentFile=`. Older packages start KumoMTA as root, so whoever took over the user `iris` could have become root with `LD_PRELOAD`. Now `init.lua` reads them as `kumod`.
- A warning of `systemctl` made a successful restart look failed, and a cluster would have repeated it.
- The socket stayed after `uninstall` and counted as a way to restart.
- An interrupted `install` was not finished by the next one.
- Any program with the name `kumod` was believed; now only those of `kumod` and root.
- A single server that does not report had no entry in Self Test.
