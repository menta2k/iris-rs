# Tasks: A standby copy of the database

- [X] T001 [US1] `data.database.hosts` with checks in crates/iris-config/src/database.rs
- [X] T002 [US1] Stored timelines with tests in crates/iris-cluster/src/database.rs
- [X] T003 [US1] Messages between nodes with tests in crates/iris-cluster/src/raft/database.rs
- [X] T004 [US1] Choosing the primary and the checks of the pool in crates/iris-db/src/follow.rs
- [X] T005 [US1] Startup, `doctor` and `proxy` in bin/iris/src
- [X] T006 [US2] Arguments, files and local PostgreSQL in bin/iris/src/database/
- [X] T007 [US2] prepare, standby, rejoin, status, promote, switchover
- [X] T008 [US3] `GET /cluster/database` and Self Test in crates/iris-api/src/handlers/database.rs
- [X] T009 [US3] Dashboard in frontend/src/components/DatabaseServers.vue
- [X] T010 Test with three nodes and Debian packages: all commands, returning primary, cut-off node
- [X] T011 docs/standby-database.md, configuration, release notes
- [X] T012 Review of code and security; full test run
