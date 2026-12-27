# Research: Provider analytics

- **D1 Provider from the server name.** Delivery records have `peer_address.name`, the MX that accepted the mail, e.g. `gmail-smtp-in.l.google.com`. That also finds hosted company domains. Failures to connect have no peer, but `site` lists the MX names, e.g. `vmta->(alt1|alt2).aspmx.l.google.com@smtp_client`. Otherwise the recipient's domain is used.
- **D2 Own hourly table instead of a continuous aggregate.** The aggregate from migration 0004 is created inside a block that swallows errors and has no refresh, and an aggregate cannot join two tables with complaints. A plain table filled by one statement per hour is testable on any PostgreSQL. Rejected: counters updated by each event, because all nodes would fight over the same rows.
- **D3 Late events.** A new column `ingested_at` (default `now()`) on both event tables tells which hours changed since the last run; these hours are computed again. Hours whose raw data was dropped receive no new events, so they stay.
- **D4 Catching up.** The first run works through old data day by day and continues where it stopped.
- **D5 Dashboard.** Totals, volume, sources and domains come from hourly tables; sizes and classifications use the last 30 days of raw data.
- **D6 Few messages.** Below 100 the rate is shown with a mark; a rate of 1 in 3 says little.
