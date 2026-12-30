# Feature Specification: An injection endpoint that GreenArrow clients can use unchanged

**Feature Branch**: `035-greenarrow-injection`
**Created**: 2026-12-29
**Status**: Draft
**Reference**: GreenArrow Engine, "HTTP Submission API" (`/api/v1/send.json`), as read on 2026-12-29

## Why

`POST /api/v1/inject` is called GreenArrow-compatible in our guides, but it is not: a request from a GreenArrow client, or from a client of the Go version, gets 404 or 422. Those clients should work after changing only the host and port.

## User stories

### US1 – One message in the GreenArrow format (P1)

1. **Given** an injection credential, **when** a client sends GreenArrow's example document to `/api/v1/send.json`, **then** the message is delivered with that subject, sender, recipients, text and HTML, and the answer is `{"success":1,"message_id":"…","result_reason":"success_immediate"}`.
2. **Given** a `mailclass`, **then** a routing rule on `X-Mail-Class` or on `X-GreenArrow-MailClass` matches the message.
3. **Given** `cc`, `bcc` or `envelope_recipients`, **then** delivery and headers are as GreenArrow describes; a `bcc` address appears in no header.
4. **Given** a complete message in `mime`, **then** it is sent as it is.
5. **Given** a wrong password, broken JSON or a missing field, **then** the answer has `success: 0`, an `error` in words, and `request_error` or `message_validation_error`.
6. **Given** a client of the Go version, **when** it sends its request to `/api/inject`, **then** it works, with the answers and HTTP statuses of the Go version.

### US2 – Many messages in one request (P1)

1. **Given** up to 500 `messages`, **then** each has its own result, in the same order, with its `id` and `attempted`.
2. **Given** an internal error at one message, **then** the ones not yet started are not attempted and say `skipped_batch_internal_error`.
3. **Given** `max_request_time`, **then** no message is started after it, and the rest say `skipped_batch_timeout`.
4. **Given** one invalid message, **then** only that one fails.
5. **Given** a body compressed with gzip or deflate, **then** it is read.

### US3 – A port of its own (P1)

Clients that send mail should not reach the admin API, so that a firewall can treat the two differently.

1. **Given** `injection.http_addr`, for example `":8025"`, **then** `/api/v1/send.json`, `/api/inject` and `/api/v1/inject` answer there, and the admin port answers all three with 404.
2. **Given** a request to the injection port for the login, any other part of the API, the metrics or the web pages, **then** the answer is 404.
3. **Given** no such setting, **then** the three are on the admin port, so an upgrade breaks no client of `/api/v1/inject`.
4. **Given** a port that is in use, or the same as another port of Iris, **then** Iris does not start and says why.
5. `/health` and `/health/traffic` answer on both ports, so a load balancer in front of the injection port can leave out a node in maintenance.

### US4 – Attachments (P2)

Files and pictures inside the message, from `content` or `content_base64`, with `content_id` and `content_disposition`; also `amp_html`.

### US5 – No message twice (P2)

1. **Given** an `idempotence_key` already used within four hours, on any node, **then** nothing is sent and the answer has `"duplicate": 1`.
2. **Given** a request with the same key still under way, **then** the answer is `duplicate_in_progress`.
3. **Given** a request that failed before the message was handed over, **then** the key can be used again.
4. **Given** that nobody can tell whether KumoMTA took the message, **then** the key stays blocked for the four hours.

## Requirements

- **FR-001** `POST` and `PUT /api/v1/send.json` and `POST /api/inject` share one implementation. `/api/v1/inject` keeps its request and answers.
- **FR-002** Fields, answers and texts follow [contracts/send-json.md](contracts/send-json.md). `/api/v1/send.json` always answers with HTTP 200, as a real GreenArrow server does (checked on 2026-12-30), and with `Content-Type: application/json`.
- **FR-003** Login is an injection credential. For clients that log in as `api` with an API key, the administrator creates a credential with the user name `api`.
- **FR-004** `headers` may be an object (GreenArrow) or a list of objects (Go version).
- **FR-005** No value can add a header or a recipient: a line break is refused unless it folds a header.
- **FR-006** Allowed From domains, suppression, signing, routing and the recipient limit of the credential apply as for all injected mail. The limit counts per message.
- **FR-007** If some recipients are refused for good, for example because they are suppressed, and others accepted, the answer is `success: 1` with the refused ones in an extra field `rejected`. If all are refused for good, it is `message_validation_error`.
- **FR-008** Recipients that could not be handed over for a temporary reason are tried once more. If that fails, the answer is `internal_error`, although a retry can then reach the others twice: twice is better than never.
- **FR-009** The body may have 25 MiB, also after decompression.
- **FR-010** The log has credential, counts and reason, never the password, the content or the key.
- **FR-011** If Valkey does not answer, messages with an `idempotence_key` fail with `internal_error`; all others go on.
- **FR-012** No migration, and the generated policy stays byte-identical. The only setting is `injection.http_addr` (`IRIS_INJECTION_HTTP_ADDR`), per node, empty by default. A change needs a restart, like that of the admin port.
- **FR-013** The guides no longer call `/api/v1/inject` GreenArrow-compatible.

- **FR-014** The log at the start says on which address injection listens, and Self Test shows the port if it is an own one.

## Differences from GreenArrow

- `individualize_messages` (templates with a list of recipients) and `route` are refused with a clear error, never ignored. See "Not included".
- `mime` without `return_path`: GreenArrow sends with an empty return address. Iris uses the address in the `From` header, because an empty one would lose bounces and would bypass the allowed From domains.
- `received_header`: the values are checked, but KumoMTA always adds its own line. It never contains the client's address.
- `injection_method`: both values are accepted and do the same.
- `success_after_throttled` is not used; Iris does not measure waiting.

- `Content-Type` of the answer: a real server says `text/html`, its documentation `application/json`. Iris follows the documentation, because text of the client in an HTML answer could run as a script.

## Success criteria

- **SC-001** Every example of the GreenArrow page that Iris supports, and the request in the Go version's tests, works with only the address changed.
- **SC-002** 500 small messages in one request are accepted within the default 31 seconds.
- **SC-003** In a test where 100 requests with the same key arrive at three nodes at once, exactly one message is delivered.
- **SC-004** Mail through real KumoMTA has the right headers, passes DKIM, and matches its routing rule.
- **SC-005** With the port set, a scan of all routes of the admin API on the injection port finds only the three endpoints and the two health checks.

## Not included

- Individualized messages. They need a template engine that works inside encoded parts. Clients can send up to 500 separate messages per request instead. A later spec, if a client needs it.
- `route`, which GreenArrow has only in CloudMTA. The mailclass chooses the route.
- Click and open tracking.
- Limiting a credential to certain mailclasses, which the Go version has.
- HTTPS on the injection port, which the Go version has. As for the admin port, a reverse proxy does it. Without one, passwords cross the network unencrypted, so the port belongs in a private network.
