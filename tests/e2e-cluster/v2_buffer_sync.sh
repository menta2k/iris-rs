#!/usr/bin/env bash
# V2 — no event loss across a Postgres outage (spec 002-cluster-ha US2,
# SC-002/SC-003). Feeds synthetic mail-log events onto the Redis stream the
# log-stream worker consumes (stub mode has no real kumod producing them),
# kills Postgres mid-stream, then restores it and asserts every event lands in
# mail_records exactly once.
set -euo pipefail
cd "$(dirname "$0")"
C="docker compose -f docker-compose.cluster.yml"
STREAM=iris.mail.events
RUN="v2-$(date +%s)"   # unique per run so prior runs' buffered events never collide

say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }
# count THIS run's rows in mail_records
pgcount() { $C exec -T pg psql -U iris -d iris -tAc \
  "select count(*) from mail_records where kumo_id like '${RUN}-%'" 2>/dev/null | tr -d '[:space:]'; }
# emit events [start..end] in ONE in-container loop (avoids per-XADD exec cost)
emit_range() { $C exec -T vk-1 sh -c \
  'for n in $(seq '"$1"' '"$2"'); do valkey-cli -c -p 6379 XADD '"$STREAM"' "*" record "{\"type\":\"Delivery\",\"id\":\"'"$RUN"'-$n\",\"recipient\":\"r$n@example.com\"}" >/dev/null; done'; }

say "0. baseline (run tag: $RUN)"
$C start pg >/dev/null 2>&1 || true
for i in $(seq 1 20); do $C exec -T pg pg_isready -U iris >/dev/null 2>&1 && break; sleep 1; done

say "1. emit 20 events with Postgres UP"
emit_range 1 20
for i in $(seq 1 20); do [ "$(pgcount)" = 20 ] && break; sleep 1; done
echo "persisted with PG up: $(pgcount)/20"
[ "$(pgcount)" = 20 ] || { echo "FAIL: not all pre-outage events persisted"; exit 1; }

say "2. kill Postgres, emit 30 more (must buffer, not persist)"
$C kill pg >/dev/null
emit_range 21 50
sleep 6
echo "persisted during outage: $(pgcount) (expected 20 — the 30 are buffered in the Valkey PEL)"

say "3. restore Postgres, expect all 50 to sync exactly once"
$C start pg >/dev/null
for i in $(seq 1 60); do [ "$(pgcount)" = 50 ] && break; sleep 2; done
final=$(pgcount)
echo "persisted after recovery: $final/50"
[ "$final" = 50 ] && echo "PASS: all 50 events persisted exactly once, zero loss across the outage" \
  || { echo "FAIL: expected 50, got $final"; exit 1; }
