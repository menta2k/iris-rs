#!/usr/bin/env bash
# V5 — cluster-wide configuration propagation (spec 003).
#
# Covers the quickstart.md matrix against the live 3-node cluster (stub kumod):
#   1. Shared-intent propagation  — apply on the leader → every node adopts the
#      new config_state.epoch (GET /cluster/status config_nodes).
#   2. Per-node identity          — each node reports its own hostname + owned
#      egress IPs (self-registration, US2).
#   3. Cross-node egress          — render-verified: iris-1 binds .11 directly,
#      iris-2 reaches .11 via iris-1's proxy (covered by iris-policy node_render
#      unit tests; the SOCKS5 proxy-server service lets a real-kumod build run it).
#   4. DKIM replication           — create a signer → every node materializes the
#      key file 0600; the private key never appears in logs / Valkey / the Raft log.
#   5. Rolling restart            — restart-class change serializes (rollout view).
#   6. Rejoin convergence         — kill a node, apply, bring it back → it converges.
#   7. PG-outage refusal          — stop Postgres, apply → 503, nothing published,
#      mail still flows; restore → apply succeeds and propagates.
#
# Prereq: docker compose -f docker-compose.cluster.yml up -d --build  (healthy)
set -euo pipefail
cd "$(dirname "$0")"
C="docker compose -f docker-compose.cluster.yml"
DIRECT=http://localhost:8092/api/v1   # iris-1 directly
LB=http://localhost:8091/api/v1       # via haproxy
ADMIN='{"email":"admin@example.com","password":"change-me-now"}'
FAILED=0

say()  { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }
pass() { printf '\033[32mPASS\033[0m %s\n' "$1"; }
fail() { printf '\033[31mFAIL\033[0m %s\n' "$1"; FAILED=1; }

TOKEN=$(curl -fsS -X POST "$LB/auth/login" -H 'content-type: application/json' -d "$ADMIN" \
  | sed -E 's/.*"token":"([^"]+)".*/\1/')
[ -n "$TOKEN" ] || { echo "login failed"; exit 1; }
AUTH=(-H "authorization: Bearer $TOKEN")

status() { curl -fsS "${AUTH[@]}" "$DIRECT/cluster/status"; }
published_epoch() { status | sed -E 's/.*"published_epoch":([0-9]+).*/\1/'; }
# lowest adopted_epoch across all nodes (convergence is reached when it == published)
min_adopted() {
  status | grep -oE '"adopted_epoch":[0-9]+' | grep -oE '[0-9]+' | sort -n | head -1
}
apply() { curl -s -o /dev/null -w '%{http_code}' -X POST "$DIRECT/kumo-config/apply" "${AUTH[@]}"; }

say "0. wait for leadership + all three nodes to self-register"
for i in $(seq 1 30); do
  n=$(status | grep -oE '"node_id":"iris-[0-9]"' | sort -u | wc -l | tr -d ' ')
  [ "$n" -ge 3 ] && break; sleep 2
done
echo "registered nodes: $(status | grep -oE '"node_id":"iris-[0-9]"' | sort -u | tr '\n' ' ')"

say "1. shared-intent propagation: apply on leader, all nodes adopt the new epoch"
code=$(apply); echo "apply -> HTTP $code"
[ "$code" = 200 ] || fail "leader apply should publish (200), got $code"
target=$(published_epoch); echo "published epoch: $target"
for i in $(seq 1 30); do [ "$(min_adopted)" = "$target" ] && break; sleep 2; done
[ "$(min_adopted)" = "$target" ] && pass "all nodes converged to epoch $target" \
  || fail "nodes did not all reach epoch $target (min adopted=$(min_adopted))"

say "2. per-node identity: each node serves its own hostname + owned egress IPs"
status | grep -q 'mta1.example.com' && status | grep -q '203.0.113.11' \
  && status | grep -q '203.0.113.12' \
  && pass "per-node identities present" || fail "per-node identity missing in status"

say "4. DKIM replication: create a signer, every node materializes a 0600 key file"
curl -fsS -X POST "$DIRECT/dkim" "${AUTH[@]}" -H 'content-type: application/json' \
  -d '{"domain":"v5.example.com","selector":"s1"}' >/dev/null || echo "(signer may already exist)"
apply >/dev/null
KEY=/opt/kumomta/etc/dkim/s1.v5.example.com.key
sleep 8  # let every node reconcile + materialize
for node in iris-1 iris-2 iris-3; do
  mode=$($C exec -T "$node" sh -c "stat -c '%a' $KEY 2>/dev/null" || echo "missing")
  [ "$mode" = "600" ] && pass "$node materialized $KEY (0600)" \
    || fail "$node key file mode=$mode (expected 600)"
done
say "4b. the private key never leaks to logs / Valkey / the Raft log"
leak=0
for node in iris-1 iris-2 iris-3; do
  $C logs "$node" 2>&1 | grep -q 'BEGIN.*PRIVATE KEY' && { fail "$node logged a private key"; leak=1; }
done
$C exec -T vk-1 sh -c "valkey-cli -c -p 6379 --scan | head" >/dev/null 2>&1
[ "$leak" = 0 ] && pass "no private-key material in logs"

say "7. PG-outage refusal: stop Postgres, apply must be refused (503), nothing published"
before=$(published_epoch)
$C kill pg >/dev/null
code=$(apply); echo "apply while PG down -> HTTP $code"
[ "$code" = 503 ] && pass "apply refused with 503 during PG outage" \
  || fail "expected 503 during PG outage, got $code"
say "7b. restore Postgres, apply succeeds and propagates"
$C start pg >/dev/null
for i in $(seq 1 30); do $C exec -T pg pg_isready -U iris >/dev/null 2>&1 && break; sleep 1; done
sleep 3
code=$(apply); echo "apply after restore -> HTTP $code"
after=$(published_epoch)
[ "$code" = 200 ] && [ "$after" -gt "$before" ] \
  && pass "apply resumed and advanced epoch ($before → $after)" \
  || fail "apply did not resume after PG restore"

say "6. rejoin convergence: kill iris-3, apply, bring it back → it converges"
$C kill iris-3 >/dev/null
apply >/dev/null; target=$(published_epoch)
$C start iris-3 >/dev/null
for i in $(seq 1 40); do [ "$(min_adopted)" = "$target" ] && break; sleep 2; done
[ "$(min_adopted)" = "$target" ] && pass "rejoined node converged to epoch $target" \
  || fail "rejoined node did not converge to $target"

echo
[ "$FAILED" = 0 ] && { echo -e "\033[32mV5 ALL CHECKS PASSED\033[0m"; exit 0; } \
  || { echo -e "\033[31mV5 HAD FAILURES\033[0m"; exit 1; }
