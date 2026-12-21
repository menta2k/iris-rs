#!/usr/bin/env bash
# V4 — Valkey master failover (spec 002-cluster-ha US5). Kills a Valkey master,
# asserts the cluster promotes its replica and recovers to cluster_state:ok, and
# that iris ingestion keeps working afterward (events still land in mail_records).
set -euo pipefail
cd "$(dirname "$0")"
C="docker compose -f docker-compose.cluster.yml"
STREAM=iris.mail.events
RUN="v4-$(date +%s)"
say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }
pgcount() { $C exec -T pg psql -U iris -d iris -tAc \
  "select count(*) from mail_records where kumo_id like '${RUN}-%'" 2>/dev/null | tr -d '[:space:]'; }
# Emit via a known-live node ($EMIT_HOST); cluster mode (-c) follows redirects.
EMIT_HOST=vk-2
emit_range() { $C exec -T "$EMIT_HOST" sh -c \
  'for n in $(seq '"$1"' '"$2"'); do valkey-cli -c -p 6379 XADD '"$STREAM"' "*" record "{\"type\":\"Delivery\",\"id\":\"'"$RUN"'-$n\",\"recipient\":\"r$n@example.com\"}" >/dev/null 2>&1 || true; done'; }
cstate() { $C exec -T "$1" valkey-cli cluster info 2>/dev/null | sed -nE 's/cluster_state:([a-z]+).*/\1/p' | tr -d '[:space:]'; }

say "0. find a Valkey master to kill"
MASTER=""; PROBE=""
for v in vk-1 vk-2 vk-3 vk-4 vk-5 vk-6; do
  r=$($C exec -T "$v" valkey-cli role 2>/dev/null | head -1 | tr -d '[:space:]')
  if [ "$r" = "master" ] && [ -z "$MASTER" ]; then MASTER=$v; else [ -z "$PROBE" ] && PROBE=$v; fi
done
echo "will kill master=$MASTER ; will query survivor=$PROBE"
[ -n "$MASTER" ] && [ -n "$PROBE" ] || { echo "FAIL: could not identify master/survivor"; exit 1; }
EMIT_HOST=$PROBE   # emit via a guaranteed survivor, not the node we kill

say "1. emit 10 events (cluster healthy)"
emit_range 1 10
for i in $(seq 1 20); do [ "$(pgcount)" = 10 ] && break; sleep 1; done
echo "persisted before failover: $(pgcount)/10"

say "2. kill master $MASTER, wait for replica promotion (cluster_state:ok)"
$C kill "$MASTER" >/dev/null
ok=""; for i in $(seq 1 30); do
  st=$(cstate "$PROBE")
  if [ "$st" = "ok" ]; then ok=1; echo "cluster recovered to state:ok after ~$((i*2))s"; break; fi
  sleep 2
done
[ -n "$ok" ] || { echo "FAIL: cluster did not recover to :ok within 60s (state=$(cstate "$PROBE"))"; exit 1; }

say "3. emit 20 more AFTER failover — ingestion must continue"
emit_range 11 30
for i in $(seq 1 40); do [ "$(pgcount)" = 30 ] && break; sleep 2; done
echo "persisted after failover: $(pgcount)/30"
[ "$(pgcount)" = 30 ] || { echo "FAIL: ingestion did not continue after Valkey failover ($(pgcount)/30)"; exit 1; }

say "4. restore $MASTER (rejoins as replica)"
$C start "$MASTER" >/dev/null
echo "PASS: cluster survived a Valkey master loss; ingestion continued with no lost events"
