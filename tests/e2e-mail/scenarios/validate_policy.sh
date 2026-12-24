#!/usr/bin/env bash
# M4 (render/lint gate, end-to-end): render an iris policy that includes a
# kumo-proxy (SOCKS5) VMTA and prove a REAL kumod accepts it (`kumod --validate`).
# Runs without the full stack — just cargo + docker — so it is CI-friendly.
set -euo pipefail
cd "$(dirname "$0")/../../.."   # repo root

IMAGE="${KUMOMTA_IMAGE:-ghcr.io/kumocorp/kumomta:latest}"
OUT="$(mktemp -d)/iris_proxy_policy.lua"

echo "rendering proxy policy via iris-policy ..."
cargo run -q -p iris-policy --example render_proxy > "$OUT"
grep -q "socks5_proxy_server" "$OUT" || { echo "FAIL: no SOCKS5 proxy source rendered" >&2; exit 1; }

echo "validating with real kumod ($IMAGE) ..."
docker run --rm -v "$OUT":/policy.lua:ro \
  --entrypoint /opt/kumomta/sbin/kumod "$IMAGE" \
  --policy /policy.lua --validate --user root

echo "validate_policy PASS: real kumod accepts the iris-generated proxy policy"
