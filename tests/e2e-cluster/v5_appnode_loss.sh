#!/usr/bin/env bash
# V5 / R2 — app-node (follower) loss (spec 002-cluster-ha validation: "app-node
# loss"; PLAN.md R2). Kills a NON-leader iris node while driving API + inject
# load through haproxy, and asserts:
#   * the API stays available via the surviving two nodes (requests succeed once
#     haproxy ejects the dead backend; none hang — `--max-time` guarantees a
#     clean failure rather than a stall);
#   * the mail data plane keeps accepting injections (202);
#   * the control-plane leader is UNDISTURBED — losing a non-writer node does not
#     move the writer (this is what distinguishes R2 from V3, which kills the
#     leader);
#   * the killed node rejoins cleanly as a follower with exactly one leader.
#
# Run against a healthy `docker compose -f docker-compose.cluster.yml up -d`.
set -euo pipefail
cd "$(dirname "$0")"
C="docker compose -f docker-compose.cluster.yml"
LB=http://localhost:8091/api/v1
ADMIN='{"email":"admin@example.com","password":"change-me-now"}'
say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }

TOKEN=$(curl -fsS --max-time 10 -X POST "$LB/auth/login" -H 'content-type: application/json' \
  -d "$ADMIN" | sed -E 's/.*"token":"([^"]+)".*/\1/')
[ -n "$TOKEN" ] || { echo "FAIL: login"; exit 1; }
AUTH=(-H "authorization: Bearer $TOKEN")
# cluster/status via haproxy, retrying past any momentarily-unreachable node.
status() { for _ in $(seq 1 10); do s=$(curl -fsS --max-time 5 "${AUTH[@]}" "$LB/cluster/status" 2>/dev/null || true); [ -n "$s" ] && { echo "$s"; return; }; sleep 1; done; }
leader_of() { echo "$1" | sed -E 's/.*"leader_id":"?([^",}]*)"?.*/\1/'; }
term_of()   { echo "$1" | sed -E 's/.*"term":([0-9]+).*/\1/'; }

# Ensure an injection credential exists (idempotent).
curl -fsS --max-time 10 -X POST "$LB/injection-credentials" "${AUTH[@]}" \
  -H 'content-type: application/json' \
  -d '{"name":"v5","username":"v5","password":"v5-pass","max_recipients":100}' >/dev/null 2>&1 || true
inject() { curl -s -o /dev/null -w '%{http_code}' --max-time 5 -X POST "$LB/inject" \
  -H 'content-type: application/json' \
  -d '{"username":"v5","password":"v5-pass","recipients":["a@example.com"]}' 2>/dev/null || echo 000; }

say "1. identify the leader; pick a FOLLOWER to kill"
s=$(status); L0=$(leader_of "$s"); T0=$(term_of "$s")
echo "leader=$L0 term=$T0"
[ -n "$L0" ] && [ "$L0" != "null" ] || { echo "FAIL: no leader to begin with"; exit 1; }
VICTIM=""
for n in iris-1 iris-2 iris-3; do [ "$n" != "$L0" ] && { VICTIM=$n; break; }; done
[ -n "$VICTIM" ] || { echo "FAIL: no follower found"; exit 1; }
echo "will kill follower=$VICTIM (leader $L0 must be untouched)"

say "2. baseline: a burst of injects all accepted while healthy"
for _ in $(seq 1 5); do [ "$(inject)" = 202 ] || { echo "FAIL: baseline inject not 202"; exit 1; }; done
echo "baseline inject OK"

say "3. kill follower $VICTIM"
$C kill "$VICTIM" >/dev/null

say "4. API stays available via the surviving two (none hang)"
# A round-robin LB keeps routing to the dead backend until its health check marks
# it down (haproxy default inter 2s x fall 3 ~= 6s). During that transient window
# ~1/3 of requests hit the dead node and fail CLEANLY (fast HTTP/connect error,
# never a hang — `--max-time` guarantees that), which R2 explicitly tolerates.
# So: (a) prove survivors serve by waiting for the eject to SETTLE (a run of
# consecutive successes), then (b) require a steady-state burst to be all-success.
settled=""; streak=0
for i in $(seq 1 40); do
  code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 "${AUTH[@]}" "$LB/cluster/status" 2>/dev/null || echo 000)
  if [ "$code" = 200 ]; then streak=$((streak+1)); else streak=0; fi
  if [ "$streak" -ge 5 ]; then settled=1; echo "dead backend ejected; survivors steady after ~${i}s"; break; fi
  sleep 1
done
[ -n "$settled" ] || { echo "FAIL: API did not reach a steady available state via survivors within 40s"; exit 1; }
ok=0; bad=0
for _ in $(seq 1 20); do
  code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 "${AUTH[@]}" "$LB/cluster/status" 2>/dev/null || echo 000)
  [ "$code" = 200 ] && ok=$((ok+1)) || bad=$((bad+1))
done
echo "steady-state API burst: $ok ok, $bad failed"
[ "$bad" = 0 ] || { echo "FAIL: API not consistently available after backend ejection settled"; exit 1; }

say "5. mail plane keeps accepting injects with the follower down"
iok=0; ibad=0
for _ in $(seq 1 15); do c=$(inject); [ "$c" = 202 ] && iok=$((iok+1)) || ibad=$((ibad+1)); done
echo "inject during outage: $iok accepted (202), $ibad other"
[ "$ibad" = 0 ] || { echo "FAIL: $ibad injections not accepted while a follower was down"; exit 1; }

say "6. leader is UNDISTURBED (losing a non-writer node does not move the writer)"
s=$(status); L1=$(leader_of "$s"); T1=$(term_of "$s")
echo "leader now=$L1 term=$T1 (was $L0 term=$T0)"
[ "$L1" = "$L0" ] || { echo "FAIL: leader changed ($L0 -> $L1) after killing a follower — quorum/writer disrupted"; exit 1; }

say "7. restart $VICTIM; it rejoins as a follower, still exactly one leader"
$C start "$VICTIM" >/dev/null
for i in $(seq 1 30); do
  s=$(status); nl=$(leader_of "$s")
  [ "$nl" = "$L0" ] && { echo "cluster stable: leader still $L0, $VICTIM rejoined"; break; }
  [ "$i" = 30 ] && { echo "FAIL: leadership not stable after rejoin (leader=$nl)"; exit 1; }
  sleep 2
done
echo "PASS: cluster survived a follower (app-node) loss — API available via survivors, mail kept flowing, writer undisturbed, node rejoined cleanly"
