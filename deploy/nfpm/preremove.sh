#!/bin/sh
set -e
# Only stop/disable the service on actual removal, NOT on upgrade — otherwise
# every package upgrade would leave iris stopped and disabled.
#   deb (prerm): "$1" is "remove" on removal, "upgrade" on upgrade.
#   rpm (preun): "$1" is "0" on removal, "1" (or more) on upgrade.
case "$1" in
    upgrade | [1-9]*) exit 0 ;;
esac
if command -v systemctl >/dev/null 2>&1; then
    systemctl stop iris || true
    systemctl disable iris || true
fi
