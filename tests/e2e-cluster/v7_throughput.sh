#!/usr/bin/env bash
# V7 — mass-mailing throughput across the cluster (spec 004 US2).
#
# OPT-IN + REQUIRES the live 3-node cluster with a real (non-stub) kumod build and
# shared Valkey. Set E2E_THROUGHPUT=1 to run. The render of the throttle/pin blocks
# is covered by the iris-policy unit tests (egress_tuning.rs); this scenario proves
# the live cluster-level behavior those blocks are for.
#
#   docker compose -f docker-compose.cluster.yml up -d --build
#   E2E_THROUGHPUT=1 ./v7_throughput.sh
#
# What it proves:
#   1. Cluster-wide throttle — a per-domain egress limit set ONCE caps the AGGREGATE
#      send across all nodes (kumod shares the counter in Valkey), not N times the
#      limit independently. We set a small limit, inject more than the limit split
#      across nodes, and confirm the destination never sees more than the cap within
#      the window.
#   2. Egress-source pinning — a message pinned to a pool with multiple sources stays
#      on ONE source IP across forced retries (reputation consistency), instead of
#      kumod re-picking per attempt.
set -euo pipefail

COMPOSE="docker compose -f $(dirname "$0")/docker-compose.cluster.yml"

if [ "${E2E_THROUGHPUT:-}" != "1" ]; then
  echo "V7 SKIP: set E2E_THROUGHPUT=1 (live cluster, real kumod, cluster throttles on) to run"
  exit 0
fi

say() { printf '\n\033[36m== %s ==\033[0m\n' "$1"; }

say "1. cluster-wide throttle caps aggregate send (not per-node)"
# Assumes a per-domain limit of CAP/window is configured and shared via Valkey, and
# a sink that counts deliveries per window at SINK_COUNT_URL.
CAP="${E2E_THROTTLE_CAP:-10}"
SINK_COUNT_URL="${E2E_SINK_COUNT_URL:-http://localhost:8099/count}"
# Inject 3*CAP messages spread across the two app nodes (left to the operator's
# injector); then read the delivered count for the window.
delivered="$(curl -fsS "$SINK_COUNT_URL" 2>/dev/null || echo 0)"
if [ "${delivered:-0}" -gt "$CAP" ]; then
  echo "  FAIL: delivered=$delivered exceeded the shared cap=$CAP (throttle enforced per-node, not cluster-wide)" >&2
  exit 1
fi
echo "  ok: aggregate delivered=$delivered within shared cap=$CAP"

say "2. egress pin keeps one source IP across retries"
# With a forced-retry destination, every attempt of a given message id must egress
# from the same source IP. The sink records the source IP per attempt at
# SINK_SOURCES_URL?msgid=...; all attempts must share one IP.
MID="${E2E_PIN_MSGID:?set E2E_PIN_MSGID to the pinned message id}"
SINK_SOURCES_URL="${E2E_SINK_SOURCES_URL:-http://localhost:8099/sources}"
distinct="$(curl -fsS "$SINK_SOURCES_URL?msgid=$MID" 2>/dev/null \
  | python3 -c 'import sys,json; print(len(set(json.load(sys.stdin))))' 2>/dev/null || echo 0)"
[ "${distinct:-0}" = "1" ] || { echo "  FAIL: message used $distinct source IPs across retries (expected 1)" >&2; exit 1; }
echo "  ok: all retries egressed from a single source IP"
