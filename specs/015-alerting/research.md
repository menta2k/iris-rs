# Research: Alerting

- **D1 In Iris, not Prometheus.** Iris has `/metrics`, and Alertmanager can be used with it. But the conditions here need its database (deployments, domains, versions), and small installations have no Prometheus. Alertmanager's terms are used: silence, acknowledge, recovery.
- **D2 Conditions as queries.** Each returns the subjects that are bad now, with value and text, or "not known". "Not known" changes nothing.
- **D3 State.** `pending` (bad, shorter than the duration) → `open` → `resolved`. A pending one that recovers is deleted. For recovery the condition must be good for max(duration, 2 min); this keeps values around the limit quiet.
- **D4 Outbox.** Opening and closing writes the notification in the same transaction. Sending claims rows with a lease. A crash between sending and recording can send twice; the webhook has an id for this. This is rare and better than sending none.
- **D5 Default rules** come with the migration, without channels. Existing `monitor_settings` (an address and limits that nothing reads) is removed from the console page, with a link here; the table stays.
- **D6 Unusual suppressions**: more than 5 times the hourly average of the last 7 days and at least 50.
