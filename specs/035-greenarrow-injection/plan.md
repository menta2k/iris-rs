# Plan: An injection endpoint that GreenArrow clients can use unchanged

## Path of a request

read and decompress → JSON → login → per message: check → build → key → SMTP → answer

- `iris-mta::mime`: builds the message with `lettre` (already used): text, HTML and AMP as alternatives, attachments around them. Refuses line breaks in names and values. No network, so all rules can be tested without a server.
- `iris-mta::submit`: an optional deadline for waiting and for the handover, and an error that tells "surely not taken" from "unknown". `/api/v1/inject` keeps its times and answers.
- `iris-core::repo::IdempotenceStore`, with `begin`, `done`, `release`; `iris-redis::idempotence` implements it.
- `iris-api::handlers::greenarrow/`: `request.rs` (fields, both forms of `headers`), `reply.rs` (reasons, texts, statuses), `batch.rs` (order, time, skipping), `body.rs` (reading and decompressing), `mod.rs` (the two routes). Login is the function that `/api/v1/inject` uses.
- `iris-api`: `build_injection_router` has the three endpoints and the health checks, nothing else, not even the web pages. `build_router` takes in the endpoints only if there is no own port. One list of routes for both, so they cannot drift apart.
- `iris-config`: `injection.http_addr`, checked against the admin port and the cluster port.
- `bin/iris/src/listen.rs`: opens both ports before serving either. If one stops, Iris stops, and systemd starts it again. This also takes lines out of `main.rs`, which is at 799 of 800.

## Decisions

- **SMTP, not KumoMTA's HTTP injection**, which the Go version used: the allowed From domains, routing and suppression are already right on this path (spec 010).
- **Own port, off by default**: opening a port by itself, or taking `/api/v1/inject` off the admin port during an upgrade, would surprise. `:8025` is suggested because the Go version used it.
- **Batch**: 8 messages of a request at a time. After an internal error or when time is up, no new one is started. The results keep their order. All requests together still use at most 64 connections.
- **Decompression** with `flate2` (already used), stopped at 25 MiB, so a small body cannot fill the memory. `deflate` with and without zlib header.
- **Key**: `iris:idem:<credential>:<SHA-256 of the key>`. `SET NX` with two minutes while under way, then four hours. Unknown outcome: four hours as "under way". Only the owner of an entry may change it.
- **HTTP 200 for failures** on `send.json`, and the order of the checks: seen on a real server (T001).
- **Mailclass in two headers**, so that rules made for either name work without a setting.

## Constitution check

Parity: closes a gap to the Go version. Tests first: every row of the contract is a test. Security: login as before, no secrets in logs, no header injection, bounded memory. Policy: unchanged. Small modules: five files. No violations.

As with `/api/v1/inject`, Iris does not limit password attempts; the guide says to do it in the reverse proxy.

## Risks

- lettre may encode a header differently from GreenArrow. The tests compare the decoded values.
- Errors after the login were not seen on a real server. Clients decide by `success` and `result_reason`, which are documented.
