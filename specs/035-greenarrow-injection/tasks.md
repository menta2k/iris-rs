# Tasks: An injection endpoint that GreenArrow clients can use unchanged

Tests come before the code in each task. US1 alone is usable.

## Base

- [X] T001 HTTP status and error texts of a real GreenArrow server for failing requests, recorded in specs/035-greenarrow-injection/contracts/send-json.md
- [X] T002 [P] Deadline and "unknown outcome" for a handover, with `/api/v1/inject` unchanged, in crates/iris-mta/src/submit.rs
- [X] T003 [P] Building a message from its fields: addresses, names, text and HTML, headers, `Message-ID`, `Date`, mailclass, line breaks refused, in crates/iris-mta/src/mime.rs

## US1 – One message (P1)

- [X] T004 [US1] Request types and checks for every row of contracts/send-json.md, including both forms of `headers` and the refused fields, in crates/iris-api/src/handlers/greenarrow/request.rs
- [X] T005 [US1] Answers, reasons and statuses in crates/iris-api/src/handlers/greenarrow/reply.rs
- [X] T006 [US1] `mime`: `Message-ID` and sender from the text, envelope recipients, in crates/iris-api/src/handlers/greenarrow/request.rs
- [X] T007 [US1] Both routes, login, second attempt for temporary refusals (FR-008), in crates/iris-api/src/handlers/greenarrow/mod.rs and crates/iris-api/src/lib.rs; contract tests with GreenArrow's examples and the Go version's request in crates/iris-api/tests/contract/greenarrow.rs

## US2 – Many messages (P1)

- [X] T008 [US2] Order, `attempted`, skipping after an error and when time is up, in crates/iris-api/src/handlers/greenarrow/batch.rs
- [X] T009 [P] [US2] gzip and deflate with the size limit, including a body that grows too large, in crates/iris-api/src/handlers/greenarrow/body.rs

## US3 – A port of its own (P1)

- [X] T010 [P] [US3] `injection.http_addr` with its checks, in crates/iris-config/src/integrations.rs, crates/iris-config/src/lib.rs and configs/iris.example.yaml
- [X] T011 [US3] The injection router, and the endpoints missing on the admin port if it is used; a test that asks every admin route on the injection port; in crates/iris-api/src/lib.rs and crates/iris-api/tests/contract/injection_port.rs
- [X] T012 [US3] Opening both ports, with a clear error if one is in use, in bin/iris/src/listen.rs and bin/iris/src/main.rs; address in the log and in Self Test

## US4 – Attachments (P2)

- [X] T013 [US4] Attachments, pictures by `content_id`, `amp_html`, in crates/iris-mta/src/mime.rs and crates/iris-api/src/handlers/greenarrow/request.rs

## US5 – No message twice (P2)

- [X] T014 [P] [US5] `IdempotenceStore` in crates/iris-core/src/repo.rs and crates/iris-redis/src/idempotence.rs, tested with real Valkey, single and cluster
- [X] T015 [US5] Key around the handover; Valkey away; unknown outcome; in crates/iris-api/src/handlers/greenarrow/batch.rs and bin/iris/src/main.rs

## Finish

- [X] T016 With real KumoMTA in containers: SC-001 to SC-005, including DKIM, routing by mailclass, allowed From domains, a suppressed recipient, KumoMTA stopped in the middle of a batch
- [X] T017 [P] Guides: new docs/greenarrow-injection.md with a move-over guide, the own port with firewall rules, and the differences; corrections in docs/migration-from-go.md, docs/authorization.md, docs/configuration.md; docs/release-notes.md
- [X] T018 Code review and security review, findings fixed; fmt, clippy, all tests

## Order

T002 and T003 → US1 → US2 → US5. US3 and US4 need only US1.
