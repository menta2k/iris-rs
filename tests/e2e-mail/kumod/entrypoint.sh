#!/bin/sh
# kumod supervisor for the mail-routing e2e.
#
# iris (live adapter) writes the generated policy to the shared /policy volume
# and then signals this supervisor:
#   - RELOAD: iris writes the policy file and touches /policy/.reload-requested.
#   - RESTART (init-block change, e.g. a new listener): iris touches
#     /policy/.restart-requested.
#
# kumod cannot hot-add a listener, so this supervisor maps:
#   - reload  -> ask the running kumod to reload its policy (bump config epoch);
#   - restart -> kill and re-exec kumod.
# A reload that needs a restart is iris's call (it sets manual_restart_required
# when no restart hook is configured); here both signals are wired so scenarios
# can exercise either path.
#
# NOTE: verify the reload mechanism against the target kumod image. The epoch
# bump below is the documented hot-reload; if the image differs, fall back to a
# process restart for both signals (set RELOAD_IS_RESTART=1).
set -eu

POLICY="${KUMOD_POLICY:-/policy/iris_generated.lua}"
RELOAD_FLAG=/policy/.reload-requested
RESTART_FLAG=/policy/.restart-requested
RELOAD_IS_RESTART="${RELOAD_IS_RESTART:-0}"
KUMOD=/opt/kumomta/sbin/kumod
KCLI=/opt/kumomta/sbin/kcli

KUMOD_USER="${KUMOD_USER:-kumod}"
SPOOL="${KUMOD_SPOOL:-/var/spool/kumomta}"

prep_spool() {
  # The iris-generated policy defines spools under $SPOOL; ensure they exist and
  # are owned by the user kumod runs as (the image dir is mode 770 kumod:kumod
  # and the data/meta subdirs don't exist yet).
  mkdir -p "$SPOOL/data" "$SPOOL/meta" 2>/dev/null || true
  chown -R "$KUMOD_USER":"$KUMOD_USER" "$SPOOL" 2>/dev/null || true
}

wait_for_policy() {
  echo "kumod-supervisor: waiting for $POLICY ..."
  while [ ! -f "$POLICY" ]; do sleep 1; done
  echo "kumod-supervisor: policy present"
}

start_kumod() {
  echo "kumod-supervisor: starting kumod --policy $POLICY (user $KUMOD_USER)"
  "$KUMOD" --policy "$POLICY" --user "$KUMOD_USER" &
  KUMOD_PID=$!
}

reload_kumod() {
  if [ "$RELOAD_IS_RESTART" = "1" ]; then
    restart_kumod; return
  fi
  # kumod watches the policy file and reloads on change (its config_epoch task),
  # so iris writing the new policy IS the reload — nothing else to do here.
  echo "kumod-supervisor: reload requested; kumod config monitor picks up $POLICY"
}

restart_kumod() {
  echo "kumod-supervisor: restarting kumod"
  kill "$KUMOD_PID" 2>/dev/null || true
  wait "$KUMOD_PID" 2>/dev/null || true
  start_kumod
}

prep_spool
wait_for_policy
start_kumod

# Record the flag mtimes we have already acted on.
last_reload=$(stat -c %Y "$RELOAD_FLAG" 2>/dev/null || echo 0)
last_restart=$(stat -c %Y "$RESTART_FLAG" 2>/dev/null || echo 0)

while true; do
  sleep 2
  # Supervise: if kumod died, bring it back.
  if ! kill -0 "$KUMOD_PID" 2>/dev/null; then
    echo "kumod-supervisor: kumod exited; restarting"
    start_kumod
  fi
  r=$(stat -c %Y "$RESTART_FLAG" 2>/dev/null || echo 0)
  if [ "$r" != "$last_restart" ]; then last_restart=$r; restart_kumod; continue; fi
  l=$(stat -c %Y "$RELOAD_FLAG" 2>/dev/null || echo 0)
  if [ "$l" != "$last_reload" ]; then last_reload=$l; reload_kumod; fi
done
