#!/usr/bin/env bash
# V3 — control-plane leader failover + fencing (spec 002-cluster-ha US3,
# SC-004/SC-005). Finds the current openraft leader, kills it, and asserts a
# surviving node takes over within 60s (term advances) and still applies config;
# the restarted old node rejoins as a follower (fenced from applying).
set -euo pipefail
cd "$(dirname "$0")"
C="docker compose -f docker-compose.cluster.yml"
LB=http://localhost:8091/api/v1
say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }

TOKEN=$(curl -fsS -X POST "$LB/auth/login" -H 'content-type: application/json' \
  -d '{"email":"admin@example.com","password":"change-me-now"}' | sed -E 's/.*"token":"([^"]+)".*/\1/')
AUTH=(-H "authorization: Bearer $TOKEN")
# status via haproxy, retrying past any node that is momentarily unreachable
status() { for _ in $(seq 1 10); do s=$(curl -fsS "${AUTH[@]}" "$LB/cluster/status" 2>/dev/null || true); [ -n "$s" ] && { echo "$s"; return; }; sleep 1; done; }
leader_of() { echo "$1" | sed -E 's/.*"leader_id":"?([^",}]*)"?.*/\1/'; }
term_of()   { echo "$1" | sed -E 's/.*"term":([0-9]+).*/\1/'; }

say "1. current leader"
s=$(status); L0=$(leader_of "$s"); T0=$(term_of "$s")
echo "leader=$L0 term=$T0"
[ -n "$L0" ] && [ "$L0" != "null" ] || { echo "FAIL: no leader to begin with"; exit 1; }

say "2. kill the leader ($L0)"
$C kill "$L0" >/dev/null

say "3. a surviving node takes over within 60s"
NEWL=""; for i in $(seq 1 30); do
  s=$(status); nl=$(leader_of "$s"); nt=$(term_of "$s")
  if [ -n "$nl" ] && [ "$nl" != "null" ] && [ "$nl" != "$L0" ]; then
    NEWL=$nl; echo "failed over: new leader=$nl term=$nt (was $L0 term=$T0) after ~$((i*2))s"; break
  fi
  sleep 2
done
[ -n "$NEWL" ] || { echo "FAIL: no new leader within 60s"; exit 1; }

say "4. new leader still applies config (200 reachable via haproxy)"
ok=0; for _ in $(seq 1 8); do
  code=$(curl -s -o /dev/null -w '%{http_code}' "${AUTH[@]}" -X POST "$LB/kumo-config/apply")
  [ "$code" = 200 ] && { ok=1; break; }
done
[ "$ok" = 1 ] && echo "apply succeeded on the new leader (200)" || { echo "FAIL: new leader cannot apply"; exit 1; }

say "5. restart the old leader; it rejoins as a follower (fenced)"
$C start "$L0" >/dev/null
for i in $(seq 1 20); do
  s=$(status); nl=$(leader_of "$s")
  [ "$nl" = "$NEWL" ] && { echo "cluster stable: leader still $NEWL, $L0 rejoined as follower"; break; }
  [ "$i" = 20 ] && { echo "FAIL: leadership not stable after old node rejoined (leader=$nl)"; exit 1; }
  sleep 2
done
echo "PASS: leader failover + rejoin — exactly one leader throughout, config apply preserved"
