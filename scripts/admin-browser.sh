#!/usr/bin/env bash
# Run only against fresh, disposable CI storage.
set -euo pipefail
: "${IRIS_TEST_DATABASE_URL:?}" "${IRIS_TEST_REDIS_URL:?}"
export IRIS_DATABASE_DSN="$IRIS_TEST_DATABASE_URL"
export IRIS_REDIS_ADDR="${IRIS_TEST_REDIS_URL#redis://}"
export IRIS_HTTP_ADDR=127.0.0.1:18080
export IRIS_SESSION_SECRET="$(openssl rand -hex 32)"
export IRIS_SECRET_KEY="$(openssl rand -hex 32)"
export IRIS_BOOTSTRAP_ADMIN_EMAIL="$(openssl rand -hex 8)@example.test"
export IRIS_BOOTSTRAP_ADMIN_PASSWORD="$(openssl rand -hex 24)"
export IRIS_E2E_EMAIL="$IRIS_BOOTSTRAP_ADMIN_EMAIL" IRIS_E2E_PASSWORD="$IRIS_BOOTSTRAP_ADMIN_PASSWORD"
export IRIS_E2E_RUN=1 IRIS_E2E_BASE_URL=http://127.0.0.1:15173
export IRIS_API_TARGET="http://$IRIS_HTTP_ADDR"
tmp=$(mktemp -d)
cleanup() {
  if [[ -n ${web:-} ]]; then kill "$web" || true; fi
  if [[ -n ${api:-} ]]; then kill "$api" || true; fi
  rm -f "$tmp/config.yaml" "$tmp/results.json"
  rmdir "$tmp"
}
trap cleanup EXIT
sed 's/mfa_required: true/mfa_required: false/' configs/iris.example.yaml > "$tmp/config.yaml"
target/debug/iris --config "$tmp/config.yaml" &
api=$!
cd frontend
node_modules/.bin/vite --host 127.0.0.1 --port 15173 --strictPort &
web=$!
for url in "$IRIS_API_TARGET/health" "$IRIS_E2E_BASE_URL"; do
  curl -fs --retry 90 --retry-connrefused --retry-delay 1 "$url" >/dev/null
done
kill -0 "$api" "$web"
PLAYWRIGHT_JSON_OUTPUT_NAME="$tmp/results.json" npm run e2e -- admin- --workers=1 --forbid-only --reporter=list,json
node -e '
  const {stats, suites} = require(process.argv[1])
  if (stats.skipped || stats.flaky || stats.unexpected) process.exit(1)
  for (const name of ["config", "lists", "monitor", "parity", "stream"]) {
    if (!suites.some(s => s.file === "admin-" + name + ".spec.ts" && s.specs.length))
      throw Error("Missing browser suite " + name)
  }
' "$tmp/results.json"
