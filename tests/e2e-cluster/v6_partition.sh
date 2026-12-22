#!/usr/bin/env bash
# V6 / R5 — network partition + split-brain avoidance (spec 002-cluster-ha
# FR-012 "no split-brain"; PLAN.md R5). Unlike V3 (which *kills* the leader),
# this ISOLATES the leader on the network (`docker network disconnect`) so it is
# still running but cannot reach its peers, haproxy, Valkey or Postgres. Asserts:
#   * the majority partition (the other two nodes) elects a NEW leader at a higher
#     term within ~60s — proving the quorum side makes progress;
#   * no split-brain: raft allows at most one leader per term, and the term
#     strictly advanced, so the isolated old leader (1 of 3 = no quorum) was
#     superseded and cannot still be an authoritative leader;
#   * on heal (`docker network connect`) the old leader rejoins as a follower and
#     the cluster converges to exactly one stable leader with quorum.
#
# NOTE: this is a *simulated* partition between containers on one host (a single
# Proxmox node / dev box cannot give a true cross-physical-host partition). The
# raft behavior exercised is identical. The iris image ships no curl/wget, so the
# isolated node is not queried directly; majority re-election at a higher term is
# the standard split-brain-avoidance proof.
#
# Run against a FRESHLY-STARTED, healthy cluster
# (`docker compose -f docker-compose.cluster.yml up -d`). One partition+heal cycle
# recovers cleanly. NOTE: openraft 0.9 is used here WITHOUT pre-vote, so a node
# isolated repeatedly (e.g. running this script several times back-to-back against
# the same long-lived cluster) keeps incrementing its term and can get stuck in a
# candidate loop while the majority stays healthy — a known no-pre-vote effect, not
# a harness bug. Recreate the cluster (`down && up`; the raft store lives in the
# container-local /tmp so it resets) between runs. Enabling openraft pre-vote would
# remove this term inflation — tracked as a follow-up in PLAN.md.
set -euo pipefail
cd "$(dirname "$0")"
C="docker compose -f docker-compose.cluster.yml"
NET=iris-e2e-cluster_default
LB=http://localhost:8091/api/v1
ADMIN='{"email":"admin@example.com","password":"change-me-now"}'
say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }

TOKEN=$(curl -fsS --max-time 10 -X POST "$LB/auth/login" -H 'content-type: application/json' \
  -d "$ADMIN" | sed -E 's/.*"token":"([^"]+)".*/\1/')
[ -n "$TOKEN" ] || { echo "FAIL: login"; exit 1; }
AUTH=(-H "authorization: Bearer $TOKEN")
status() { for _ in $(seq 1 10); do s=$(curl -fsS --max-time 5 "${AUTH[@]}" "$LB/cluster/status" 2>/dev/null || true); [ -n "$s" ] && { echo "$s"; return; }; sleep 1; done; }
leader_of() { echo "$1" | sed -E 's/.*"leader_id":"?([^",}]*)"?.*/\1/'; }
term_of()   { echo "$1" | sed -E 's/.*"term":([0-9]+).*/\1/'; }
quorum_of() { echo "$1" | grep -o '"has_quorum":[a-z]*' | sed -E 's/.*:([a-z]+)/\1/'; }

say "1. current leader"
s=$(status); L0=$(leader_of "$s"); T0=$(term_of "$s")
echo "leader=$L0 term=$T0 has_quorum=$(quorum_of "$s")"
[ -n "$L0" ] && [ "$L0" != "null" ] || { echo "FAIL: no leader to begin with"; exit 1; }
CT="iris-e2e-cluster-${L0}-1"   # container name for the leader

# Always heal on exit, even on failure, so we never leave a node partitioned.
cleanup() { docker network connect "$NET" "$CT" >/dev/null 2>&1 || true; }
trap cleanup EXIT

say "2. partition the leader ($L0) from the network"
docker network disconnect "$NET" "$CT" >/dev/null
echo "isolated $CT from $NET"

say "3. majority elects a NEW leader at a higher term within 60s"
NEWL=""; T1=""
for i in $(seq 1 30); do
  s=$(status); nl=$(leader_of "$s"); nt=$(term_of "$s"); q=$(quorum_of "$s")
  if [ -n "$nl" ] && [ "$nl" != "null" ] && [ "$nl" != "$L0" ] && [ "$q" = "true" ]; then
    NEWL=$nl; T1=$nt; echo "majority elected new leader=$nl term=$nt quorum=$q after ~$((i*2))s (was $L0 term=$T0)"; break
  fi
  sleep 2
done
[ -n "$NEWL" ] || { echo "FAIL: majority did not elect a new quorum leader within 60s"; exit 1; }

say "4. split-brain avoidance: the term strictly advanced"
# Raft guarantees <=1 leader per term; a strictly higher term on the quorum side
# means the old leader's term was superseded, and the isolated node (1 of 3) has
# no majority to elect itself — so there is no second authoritative leader.
[ -n "$T0" ] && [ -n "$T1" ] && [ "$T1" -gt "$T0" ] \
  || { echo "FAIL: term did not advance ($T0 -> $T1) — cannot confirm the old leader was superseded"; exit 1; }
echo "term advanced $T0 -> $T1; isolated $L0 cannot hold quorum (1/3) ⇒ no split-brain"

say "5. heal the partition (reconnect $L0)"
docker network connect "$NET" "$CT" >/dev/null
trap - EXIT   # healed; drop the safety net

say "6. cluster converges to exactly one leader; $L0 rejoins (no split-brain)"
# `cluster/status` reports the *local* node's view, and haproxy round-robins, so a
# just-rejoined node transiently answers leader_id=null while it re-syncs. That is
# ABSENCE of a leader (tolerated), never a *competing* leader. The robust assertion
# over a window of reads is therefore: the set of distinct NON-null leaders is
# exactly one (convergence + no split-brain), quorum=true is observed, and the term
# never regresses. Give the rejoined node a few seconds to catch up first.
sleep 8
declare -A seen_leaders=(); q_ok=0; maxterm=0; reads=0
for _ in $(seq 1 18); do
  s=$(status); nl=$(leader_of "$s"); nt=$(term_of "$s"); q=$(quorum_of "$s")
  reads=$((reads+1))
  [ -n "$nl" ] && [ "$nl" != "null" ] && seen_leaders["$nl"]=1
  [ "$q" = "true" ] && q_ok=$((q_ok+1))
  case "$nt" in ''|*[!0-9]*) ;; *) [ "$nt" -gt "$maxterm" ] && maxterm=$nt ;; esac
  sleep 1
done
leaders="${!seen_leaders[*]}"
echo "distinct non-null leaders over $reads reads: [$leaders]; quorum=true seen $q_ok/$reads; maxterm=$maxterm"
nleaders=$(echo "$leaders" | wc -w)
[ "$nleaders" = 1 ] || { echo "FAIL: expected exactly one leader after heal, saw [$leaders] (split-brain or no convergence)"; exit 1; }
[ "$q_ok" -gt 0 ] || { echo "FAIL: cluster never reported quorum after heal"; exit 1; }
[ "$maxterm" -ge "$T1" ] || { echo "FAIL: term regressed after heal ($T1 -> $maxterm)"; exit 1; }
echo "PASS: partition tolerated — majority re-elected '$leaders' at term $maxterm (>=$T1), no split-brain, old leader $L0 rejoined and the cluster converged to a single leader"
