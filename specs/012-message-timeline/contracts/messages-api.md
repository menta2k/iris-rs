# API: messages

All under `/api/v1`, permission `mail:read`.

- `GET /messages?recipient=&sender=&message_id=&from=&to=&page=&page_size=` → `{ data: [{ message_id, sender, recipient, domain, status, last_event_at, attempts, response, egress_source }], meta: { page, page_size, has_more } }`. `status` is the type of the result, or `Queued` if there is none yet. 400 without a search term, or if the range is over 90 days.
- `GET /messages/{message_id}` → `{ data: { message, events: [...], details_recorded: bool } }`. 404 if nothing is known.
- `GET /messages/storage-estimate` → `{ data: { messages_per_day, bytes_per_event, bytes_per_day_min, bytes_per_day_max, retention_days, current_bytes } }`. Permission `settings:read`.
- `PUT /global-settings` accepts `record_message_events` (optional; missing keeps the value). `applies.record_message_events` is `apply`.
