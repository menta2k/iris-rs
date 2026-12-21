#!/usr/bin/env bash
# Smoke + V1 check for the 3-node cluster harness (spec 002-cluster-ha).
# Assumes `docker compose -f docker-compose.cluster.yml up -d` is healthy.
#
#   ./smoke.sh            # smoke: leadership + login + inject
#   ./smoke.sh v1         # also run V1: kill the Postgres node, re-inject
set -euo pipefail

COMPOSE="docker compose -f $(dirname "$0")/docker-compose.cluster.yml"
DIRECT=http://localhost:8092/api/v1   # iris-1 directly
LB=http://localhost:8091/api/v1       # via haproxy (round-robin)
ADMIN='{"email":"admin@example.com","password":"change-me-now"}'

say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }

say "1. admin login (via haproxy)"
TOKEN=$(curl -fsS -X POST "$LB/auth/login" -H 'content-type: application/json' -d "$ADMIN" \
  | sed -E 's/.*"token":"([^"]+)".*/\1/')
[ -n "$TOKEN" ] && echo "got JWT (${#TOKEN} chars)" || { echo "login failed"; exit 1; }
AUTH=(-H "authorization: Bearer $TOKEN")

say "2. leadership formed (cluster/status is RBAC-gated, needs the token)"
for i in $(seq 1 30); do
  s=$(curl -fsS "${AUTH[@]}" "$DIRECT/cluster/status" 2>/dev/null || true)
  echo "$s" | grep -q '"leader_id":"iris-' && { echo "leader: $s"; break; }
  [ "$i" = 30 ] && { echo "NO LEADER after 30 tries: $s"; exit 1; }
  sleep 2
done

say "3. create an injection credential"
curl -fsS -X POST "$LB/injection-credentials" "${AUTH[@]}" -H 'content-type: application/json' \
  -d '{"name":"smoke","username":"smoke","password":"smoke-pass","max_recipients":100}' >/dev/null \
  && echo "credential created" || echo "credential may already exist (ok)"

say "4. inject a message (via haproxy)"
code=$(curl -s -o /dev/null -w '%{http_code}' -X POST "$LB/inject" -H 'content-type: application/json' \
  -d '{"username":"smoke","password":"smoke-pass","recipients":["a@example.com"]}')
echo "inject -> HTTP $code"; [ "$code" = 202 ] || { echo "inject not accepted"; exit 1; }

if [ "${1:-}" = "v1" ]; then
  say "V1. kill the Postgres node"
  $COMPOSE kill pg
  # Warm paths now served from Valkey (injection auth) + applied policy.
  say "V1. inject while Postgres is DOWN (expect still 202)"
  ok=0; fail=0
  for _ in $(seq 1 10); do
    code=$(curl -s -o /dev/null -w '%{http_code}' -X POST "$LB/inject" -H 'content-type: application/json' \
      -d '{"username":"smoke","password":"smoke-pass","recipients":["a@example.com"]}')
    [ "$code" = 202 ] && ok=$((ok+1)) || fail=$((fail+1))
    sleep 1
  done
  echo "during outage: $ok accepted, $fail rejected"
  say "V1. restore Postgres"
  $COMPOSE start pg
  [ "$fail" = 0 ] && echo "PASS: mail kept flowing through the Postgres outage" \
    || { echo "FAIL: $fail injections rejected during outage"; exit 1; }
fi

say "DONE"
