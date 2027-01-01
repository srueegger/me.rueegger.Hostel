#!/usr/bin/env bash
# Runs a command in its own D-Bus session with its own XDG_RUNTIME_DIR.
# dbus-run-session alone is not enough on a desktop: GTK activates a second
# document portal on the new bus, which mounts over $XDG_RUNTIME_DIR/doc of
# the real session and takes that mount with it when it ends. After that no
# Flatpak starts any more until the portal is restarted.
# Usage: scripts/private-session.sh <command> [arguments]
set -euo pipefail

RUNTIME_DIR="$(mktemp -d /tmp/hostel-run.XXXXXX)"
chmod 700 "$RUNTIME_DIR"
cleanup() {
    # The portal unmounts when its bus is gone; make sure before deleting.
    if command -v fusermount3 > /dev/null; then
        for _ in 1 2 3 4 5; do
            grep -q " $RUNTIME_DIR/" /proc/self/mountinfo || break
            fusermount3 -u -z "$RUNTIME_DIR/doc" 2> /dev/null || sleep 0.2
        done
    fi
    rm -rf --one-file-system "$RUNTIME_DIR"
}
trap cleanup EXIT

env -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR="$RUNTIME_DIR" \
    dbus-run-session -- "$@"
