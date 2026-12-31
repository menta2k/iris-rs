# Contract: Message Investigation API

All under `/api/v1`, permission `mail:read`.

## GET /messages/:id/investigation

`:id` is the message (submission) id. `404` if unknown.

```json
{ "data": {
  "message": { "id": "…", "recipient": "…", "state": "delivered|waiting|failed", "finished": true },
  "recording": { "facts": true, "attempts": false, "since": "2027-01-02T10:00:00Z" },
  "submission": { "via": "10.0.0.5:587", "by": "app-mailer", "kind": "smtp|inject|inbound",
                  "client_address": "10.0.0.20", "at": "…" },
  "routing": { "rule": {"name": "Newsletters", "exists": true},
               "group": {"name": "bulk", "exists": true},
               "vmta": {"name": "vmta-3", "exists": true},
               "source_address": "203.0.113.7", "node": "…",
               "config_version": {"number": 12, "kept": true, "current": 15} },
  "authentication": { "dkim": {"signed": true, "domain": "example.com", "selector": "s1", "exists": true},
                      "return_address": "b+…@bounce.example.com" },
  "delivery": { "attempts_recorded": true, "attempt_count": 3, "next_attempt": null,
                "attempts": [ { "at": "…", "peer": "mx.example.net", "source_address": "203.0.113.7",
                                "code": 421, "response": "…", "cause": "temporary", "result": "deferred" } ],
                "result": { "kind": "Delivery", "at": "…", "response": "250 …" } },
  "siblings": [ { "id": "…", "recipient": "…", "state": "delivered" } ]
} }
```

A part that was not recorded is `null`, never a guess. No field holds a password, key or message content.

## GET /messages (existing; new query parameters)

`submitted_by`, `submitted_via`, `source_address`, `vmta`, `group`, `provider`, `node`, `response_code` (`421` or `4xx`), `attempts_min`, `attempts_max`, `config_version`. Unknown or malformed values: `400` naming the parameter. The answer gains `meta.facts_since` (null while never recorded).

## GET /messages/filters

Known values for the choosing filters: `{ "data": { "vmtas": [], "groups": [], "providers": [], "nodes": [], "config_versions": [] } }`.

## Global settings

`record_message_facts` in `GET`/`PUT /global-settings`, `applies: "apply"`.

## As built

- `routing.no_group` (boolean): routing chose no group. `routing.group` can name a single VMTA.
- No `siblings` and no injection credential: see spec.md, "As built".
- `response_code` matches any recorded answer of a message.
- `facts_since`: when the oldest kept configuration version that records the facts was applied; null if none.
