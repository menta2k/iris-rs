# Contract: `/api/v1/send.json` and `/api/inject`

`POST` or `PUT` (`/api/inject`: `POST`), JSON, optionally `Content-Encoding: gzip` or `deflate`.

## Request

| Field | Rule |
|---|---|
| `username`, `password` | Required. Injection credential. |
| `message` or `messages` | Exactly one. `messages`: 1 to 500. |
| `max_request_time` | 1 to 60 seconds, default 31. |
| `injection_method` | `redis` or `qmqp`, no effect. Anything else: `request_error`. |

## Message

| Field | Rule |
|---|---|
| `id` | Returned with the result. |
| `subject`, `from_email`, `to` | Required, unless `mime` is given. |
| `html`, `text` | At least one. |
| `amp_html` | Only together with `html` or `text`. |
| `from_name` | Name in `From`. |
| `to`, `cc` | List of `{email, name}`. `name` is optional. |
| `bcc` | List of addresses. In no header. |
| `envelope_recipients` | List of addresses. If given, delivery goes only to these. |
| `return_path` | Envelope sender. Default: `from_email`; with `mime`, the address in `From`. |
| `mailclass` | Written as `X-Mail-Class` and `X-GreenArrow-MailClass`. Wins over the same names in `headers`. A client that sends only the header `X-GreenArrow-MailClass` gets the same effect. |
| `headers` | Object, or list of objects. `From`, `To`, `Cc`, `Bcc`, `Subject`, `MIME-Version` and `Content-*` are refused, because the fields decide them. Each name once, at most 100. |
| `message_id_domain` | Domain of the generated `Message-ID`. Default: the domain of `from_email`. |
| `mime` | Complete message with one `From`. Needs `envelope_recipients`. Not together with `html`, `text`, `amp_html`, `subject`, `to`, `cc`, `bcc`, `from_email`, `from_name`, `attachments`, `message_id_domain`, `headers`. |
| `attachments` | List of `{filename, content_type, content or content_base64, content_id, content_disposition, allow_content_id_as_localpart_only}`. `content_disposition`: `inline` (default) or `attachment`. At most 100. |
| `idempotence_key` | Not empty. Counts per credential, for four hours. |
| `received_header` | `none`, `show_source`, `hide_source`. Checked only. |
| `individualize_messages: true`, `route` | `message_validation_error`: not supported. |

`null` counts as absent. Unknown fields are ignored. `Date` and `Message-ID` are added if missing, except in `mime`: there `Message-ID` is not generated.

## Answer

One message: `{"success":1,"message_id":"…","result_reason":"success_immediate"}`

Several: `{"success":1,"messages":[{"success":1,"message_id":"…","attempted":1,"id":"1","result_reason":"success_immediate"}, …]}`

- `message_id`: a generated one without angle brackets, one from `headers` with them. For `mime`, without them, and absent if the message has none.
- `duplicate`: 0 or 1, only if a key was given. With 1, `message_id` is `null` and the reason `duplicate`.
- `rejected`: `[{"address","reason"}]`, only if there are any. An addition by Iris.
- Simulated mode (KumoMTA not connected) adds `"simulated": true`, as in `/api/v1/inject`.

| `result_reason` | When | Retry |
|---|---|---|
| `success_immediate` | KumoMTA has taken the message | no |
| `duplicate` | key already used | no |
| `duplicate_in_progress` | the same key is under way, or its outcome is unknown | yes |
| `message_validation_error` | the message is wrong, or all recipients were refused for good | no |
| `request_error` | login, JSON, size, `message` missing | no |
| `internal_error` | KumoMTA, or Valkey for a key, did not answer | yes |
| `aborted_after_throttled` | time ran out while waiting for a free connection; "not attempting because message injection has taken too long" | yes |
| `skipped_batch_internal_error` | "not attempting due to previous internal errors" | yes |
| `skipped_batch_timeout` | "not attempting because previous messages have taken too long" | yes |

Texts of a `request_error`, checked in this order, as a real server gives them:

| Case | `error` |
|---|---|
| `Content-Type` is not `application/json`, also for `GET` | `requires content-type of application/json` |
| Empty or too large | `no data in POST or PUT payload, or maximum payload size exceeded` |
| Not gzip although the header says so | `unable to un-gzip data` |
| Broken JSON | `unable to decode json` |
| JSON, but not an object | `request must be a JSON object` |
| `username` missing (the same for `password`) | `need key 'username'` |
| Wrong login | `incorrect username/password` |

Methods other than `POST` and `PUT` get `use POST or PUT` after the check of the content type. If too many large requests come at once, the answer is `internal_error`.

Everything else in the request is checked only after the login. Those texts were not seen, because that needs a real login; Iris uses its own words with the documented `result_reason`.

A message whose handover has begun gets 10 seconds beyond `max_request_time`; then its outcome is unknown and it is an `internal_error`.

## HTTP status

- `/api/v1/send.json`: 200, always, also for `GET`.
- `/api/inject`: 200, 400 (request or message), 401 (login), 502 (KumoMTA), 500 (other), 405 (method), as in the Go version. For `messages`, which the Go version did not have, 200 if the request as a whole was accepted.
