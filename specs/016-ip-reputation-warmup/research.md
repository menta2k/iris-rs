# Research: IP reputation and warm-up

Tried on kumod 2026.12.14.

- **D1 `additional_source_selection_rates`** with `3/day,max_burst=3`: of 12 messages to one domain 3 went through the warming source and 9 through the other. With no other source: `no sources for ... are eligible for selection at this time`, and the message waits. This is exactly what is wanted, and across all destinations.
- **D2 Value from Redis.** The limit changes daily and on bad signals, which must not publish other unapplied changes. The policy already reads suppressions from Redis in the same way. The value is cached for 60 seconds; if Redis does not answer, the last value is used, and before any was read, the value known at Apply.
- **D3 All nodes together.** Limits are counted per kumod unless shared limits (`cluster_throttles`) are on. Without them the day's number is divided by the number of nodes that are not in maintenance. This may send less, never more.
- **D4 Burst.** `max_burst` equal to a 24th of the number, at least 1: spreads mail over the day and keeps within 105%.
- **D5 Rejected: shaping files.** The template's shaping helper has warm-up settings, but needs files on every node.
- **D6 Existing schedules** have free-form `curve`. They become `draft`.
- **D7 State of an IP.** Bad: listed, or over a limit. Watch: over half of a limit, or reverse DNS wrong. Unknown: fewer than 100 messages and nothing bad. Limits: bounces 5%, deferrals 20%, complaints 0.1% (Google and Yahoo ask to stay under 0.1% and never reach 0.3%).
