# Plan: Names of routing rules

The policy notes the name in the metadata `iris_rule` of a message (empty: no rule matched), and
KumoMTA adds it to every log record (`log_parameters.meta`). The log worker stores it in
`mail_records.routing_rule` and `mail_events.routing_rule` (null: not known). The statistics job
counts it into `routing_stats_hourly`, a table of its own, because nodes of the previous version
write to `mail_stats_hourly` with its present key.

Uniqueness is checked by the API and not by an index: two rules with one name are only counted
together, while an index could stop restoring a version.
