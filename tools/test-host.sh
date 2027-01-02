#!/bin/sh
# Tries the scanner host's startup entries and the sharing program on this computer, with the
# simulator: `flexctl service install`, `status` and `remove` against the real launchd, systemd or
# Task Scheduler, then flexdrum-host as an installer stops it. Leaves nothing behind. CI runs it on
# macOS and Windows. It refuses when this user already has a scanner host at login.
set -eu
cd "$(dirname "$0")/.."
# PACKAGES holds cargo's -p options when more than the two are built already (CI).
# shellcheck disable=SC2086
cargo build --locked ${PACKAGES:--p flexctl -p flexdrum-host}
echo "built"
bin=${CARGO_TARGET_DIR:-target}/debug
dir=$(mktemp -d)
# Windows programs need a Windows path.
command -v cygpath >/dev/null 2>&1 && dir=$(cygpath -m "$dir")
export FLEXDRUM_CONFIG_DIR="$dir"
status() { "$bin/flexctl" service status; }
fail() {
    echo "error: $1" >&2
    status >&2 || true
    cat "$dir"/Logs/host*.log >&2 2>/dev/null || true
    exit 1
}
status | grep -q "^Service: not installed" || { echo "flexctl service is installed here already" >&2; exit 1; }
trap '"$bin/flexctl" service remove --force >/dev/null 2>&1 || true; rm -rf "$dir"' EXIT

"$bin/flexctl" service install --sim --port 48951 || fail "the service does not install"
status | grep -q "on port 48951, the flexctl service" || fail "the service does not run"
# Again, with other options: it replaces the first.
"$bin/flexctl" service install --sim --port 48952 || fail "the service does not install again"
status | grep -q "on port 48952" || fail "the service kept its old options"
"$bin/flexctl" service remove || fail "the service does not go away"
status | grep -q "^Service: not installed" || fail "the startup entry stays"
status | grep -q "^Scanner host: not running" || fail "the host still runs"
echo "ok    flexctl service"

"$bin/flexdrum-host" --sim >/dev/null 2>&1 &
n=0
until status | grep -q "Flexdrum"; do
    n=$((n + 1))
    [ $n -lt 40 ] || fail "flexdrum-host does not start"
    sleep 0.5
done
"$bin/flexdrum-host" --stop-for-update || fail "flexdrum-host does not stop for an update"
status | grep -q "^Scanner host: not running" || fail "flexdrum-host still runs"
echo "ok    flexdrum-host"
