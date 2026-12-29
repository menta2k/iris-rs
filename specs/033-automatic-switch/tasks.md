# Tasks: Automatic switch of the database

- [X] T001 Prototype with three real servers, 20 failures under writes. Stop if a confirmed write is missing
- [ ] T002 [US1] Three servers in `data.database.hosts`; `follow` and the commands with more than one standby
- [ ] T003 [US1] `prepare` / `standby`: a slot per standby, names, synchronous writes, the row, the rights
- [X] T004 [US1] Entries of the log, with tests for order, repetition and an old leader
- [X] T005 [US1] Rules: when to switch, whom to choose, with tests for every row of the spec
- [ ] T006 [US1] Steps on the servers, and the watcher on the leader
- [ ] T007 [US1] The leader role follows the primary
- [ ] T008 [US2] Repair with `pg_rewind` or a full copy; the socket
- [ ] T009 [US3] `iris database auto`, API, dashboard, Self Test, alert
- [ ] T010 [US3] `switchover` and `promote` with three servers
- [ ] T011 Guide, release notes
- [ ] T012 The crash test with Iris itself; code and security review; all tests
