#!/usr/bin/env bash
# V6 — suppressions that exist only in Valkey are imported from EVERY primary of
# a cluster (spec 009 FR-004), and the lookup is written, cleaned and refilled
# across all of them.
#
# Self-contained: starts its own 3-primary Valkey cluster and Postgres on
# loopback ports, and removes both at the end. Does not touch the stack of
# docker-compose.cluster.yml.
set -euo pipefail
cd "$(dirname "$0")/../.."
# The cluster bus uses port + 10000, which must stay below 65536.
PORTS=(17001 17002 17003)
PG_PORT=${PG_PORT:-57432}
VK="iris-v6-valkey-$$"
PG="iris-v6-pg-$$"
say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }
cleanup() { docker rm -f "$VK" "$PG" >/dev/null 2>&1 || true; }
trap cleanup EXIT

say "1. start a 3-primary Valkey cluster and Postgres"
publish=(); for p in "${PORTS[@]}"; do publish+=(-p "127.0.0.1:$p:$p"); done
# All nodes share one container, so 127.0.0.1 is right from inside and outside.
docker run -d --name "$VK" "${publish[@]}" valkey/valkey:8-alpine sh -c "
  for p in ${PORTS[*]}; do
    mkdir -p /tmp/\$p; cd /tmp/\$p
    valkey-server --port \$p --cluster-enabled yes --cluster-announce-ip 127.0.0.1 \
      --protected-mode no --save '' --appendonly no &
  done; wait" >/dev/null
docker run -d --name "$PG" -p "127.0.0.1:$PG_PORT:5432" \
  -e POSTGRES_USER=iris -e POSTGRES_PASSWORD=iris -e POSTGRES_DB=iris \
  timescale/timescaledb:latest-pg16 >/dev/null
wait_for() { for _ in $(seq 1 60); do "$@" >/dev/null 2>&1 && return; sleep 1; done; echo "FAIL: timeout: $*"; exit 1; }
for p in "${PORTS[@]}"; do wait_for docker exec "$VK" valkey-cli -p "$p" ping; done
docker exec "$VK" valkey-cli --cluster create "${PORTS[@]/#/127.0.0.1:}" --cluster-yes >/dev/null
wait_for sh -c "docker exec $VK valkey-cli -p ${PORTS[0]} cluster info | grep -q cluster_state:ok"
# The image restarts Postgres once during its setup; a query over TCP is only
# answered by the final server.
wait_for docker exec "$PG" psql -h 127.0.0.1 -U iris -c 'select 1'

say "2. import, delete and refill across all primaries"
seeds=$(printf 'redis://127.0.0.1:%s,' "${PORTS[@]}")
IRIS_TEST_REDIS_CLUSTER=${seeds%,} \
IRIS_TEST_DATABASE_URL="postgres://iris:iris@127.0.0.1:$PG_PORT/iris" \
  cargo test -q -p iris-workers --test suppression_sync -- --ignored --exact \
    the_import_covers_every_primary_of_a_cluster
echo "PASS: suppressions of every primary are imported and stay in step"
