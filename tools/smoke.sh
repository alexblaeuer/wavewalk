#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Starts the app with invented networks on a virtual display and checks that it
# shows its window, keeps running and reports no problems. Never touches your
# desktop, settings or Wi-Fi: home and runtime folder are temporary, the private
# D-Bus cannot start services, and the system bus is out of reach.
# Needs xvfb-run, dbus-run-session and xwininfo.
#
#     tools/smoke.sh [path to the program]
set -euo pipefail

bin=$(realpath "${1:-target/debug/wavewalk}")
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
export bin out HOME="$out/home" XDG_RUNTIME_DIR="$out/runtime"
export GSETTINGS_BACKEND=memory GDK_BACKEND=x11 GSK_RENDERER=cairo GTK_A11Y=none
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$out/no-system-bus"
unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"
cat > "$out/bus.conf" <<END
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=$out</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
END
cat > "$out/check.sh" <<'END'
"$bin" --mock 40 &
app=$!
trap 'kill "$app" 2>/dev/null' EXIT
for _ in $(seq 40); do
    kill -0 "$app" 2>/dev/null || { echo "the app ended by itself"; exit 1; }
    if xwininfo -name Wavewalk 2>/dev/null | grep -q 'Map State: IsViewable'; then
        # Time for a few scans.
        sleep 5
        kill -0 "$app" 2>/dev/null || { echo "the app ended by itself"; exit 1; }
        exit 0
    fi
    sleep 0.5
done
echo "no window after 20 seconds"
exit 1
END
fail() {
    echo "FAIL: $1"
    cat "$out/log"
    exit 1
}

timeout 60 dbus-run-session --config-file="$out/bus.conf" -- \
    xvfb-run -a bash "$out/check.sh" > "$out/log" 2>&1 || fail "the app did not start or keep running"
if grep -E 'CRITICAL|WARNING|panicked' "$out/log"; then fail "there were problems"; fi
echo "smoke test passed"
