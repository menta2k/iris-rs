# Admin interface contract

Paths relative to `/api/v1`. Existing bearer authentication, JSON `{data}` and `{error:{code,message,details?}}` conventions apply unless noted. Empty 204 replies require no parsing. Use existing permission checks for every request. Capture the method, path, required fields, status, response types and nullability in served OpenAPI and client regression fixtures.

## US1 · FR-001–003, FR-007

| Method and path | Authority | Request → result |
| --- | --- | --- |
| POST /auth/password | signed-in | current_password, new_password → data.ok. Incorrect current password returns 401 inline |
| GET /roles | user:read | role names available to assign |
| POST /users | user:write | email, password, roles, optional enabled → created user |
| PATCH /users/{id} | user:write | roles as names → updated user. Unknown names fail validation, last-owner conflict returns 409 |
| POST /users/{id}/password | user:write | new_password → data.ok |
| POST /monitoring/accounts or /injection-credentials | monitoring:write or injection:write respectively | existing create fields including mandatory password → created public row |
| PUT /monitoring/accounts/{id}/password or /injection-credentials/{id}/password | corresponding write | password → 204 |
| PUT /injection-credentials/{id}/enabled | injection:write | enabled boolean → public row |
| DELETE /injection-credentials/{id} | injection:write | 204 |

Read accounts with the corresponding read grant. Preserve passwords on unrelated edits. Show validation errors next to the relevant field. Never log request bodies. Clear local session and request login after changing one's own roles. Existing session expiry rules remain.

## US2 · FR-004–005

GET accepts page, page_size and optional q per [data model](../data-model.md). Return `{data: [...], meta: {total,page,page_size}}`. All filters combine with AND. Search visible values including human-readable status labels and displayed date representations. Exclude passwords, raw message content and hidden details. Match percent and underscore literally. Preserve primary sort with unique ID tie-breaker.

| Path | Permission | Search scope |
| --- | --- | --- |
| /users | user:read | email, assigned roles, enabled and MFA status |
| /audit | audit:read | time, actor, action, displayed target and outcome. Detail comes from selected row |
| /worker-errors | worker-logs:read | time, worker, error |
| /bounces | mail:read | recipient, domain, classification, response, time. Keep Bounce restriction |
| /dsn-messages | mail:read | recipient, classification, diagnostic, time |
| /feedback-reports | mail:read | feedback type, original recipient, verified, time |
| /dmarc/reports | mail:read | organization, domain, report ID, received time |
| /rspamd-results | rspamd:read | message ID, score, action, time |
| /monitoring/probes | monitoring:read | subject, status, placement, reason, sent time. Preserve account_id |

Unpaged resources keep local filtering. Cancel obsolete reads and ignore late completions. Never automatically repeat writes. Keep errors distinct from empty results.

## US3 · FR-006–007

| Method and path | Permission | Contract |
| --- | --- | --- |
| PATCH /dkim-domains/{id}/enabled | dkim:write | enabled → data.id, data.enabled |
| POST /blueprints/seed | vmta:write | no body → data.created count. Preserve same-name rows |
| DELETE /inbound-routes/{id} | webhook:write | 204 |
| DELETE /subject-classifications/{id} or /event-processors/{id} | settings:write | 204 |
| POST /event-processors/{id}/test | settings:write | 409 with integration reason for existing processor, 404 if missing |

## US4 · FR-008–009

| Method and path | Permission | Contract |
| --- | --- | --- |
| GET /monitoring/probes/{id}/raw | monitoring:read | data.raw string or null. Load on demand |
| GET /monitoring/probes/{id}/events | monitoring:read | data array of id, event, detail, occurred_at |
| GET /dmarc/domains | mail:read | data array of domain and reports, global counts independent of page search |
| GET /dmarc/reports | mail:read | each row embeds records with source_ip, count, disposition, dkim_result, spf_result |
| GET /system-monitor | settings:read | data includes enabled, notify_email, thresholds |
| PUT /system-monitor | settings:write | send all three settings → persisted settings |
| POST /system-monitor/test | settings:write | no body. Show data.summary and simulated flag if set, 409 disabled, 502 failed channel summary |

## US5 · FR-003, FR-010

GET /events/stream requires mail:read for the current mail feed. Check other publishers before narrowing a shared stream and filter by permission if needed. Consume text/event-stream data frames with topic mail as refresh hints. Ignore keepalives. Reload /mail-records on connection and coalesce concurrent hints into one trailing refresh. Retry network failures, EOF, 429 and 5xx. Stop on other rejected responses, invalid content type or explicit abort. Keep the existing manual list usable.

## All stories · FR-011

For each listed operation compare router behavior, served schema and a real client request/response example. Include permission denial, invalid input and empty success where applicable. A removed action, changed verb, missing required field, incompatible response or absent pagination metadata must fail CI. Scope comparisons to this matrix.
