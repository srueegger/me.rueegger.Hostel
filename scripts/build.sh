#!/usr/bin/env bash
# Builds the GNOME app on this machine.
# Usage: scripts/build.sh [debug|release]
set -euo pipefail
source "$(dirname "$0")/common.sh"
PROFILE="${1:-debug}"

case "$PROFILE" in
    debug)   BUILD_DIR="build" ;;
    release) BUILD_DIR="build/release" ;;
    *) echo "Usage: $0 [debug|release]" >&2; exit 1 ;;
esac

if [ ! -f "$BUILD_DIR/build.ninja" ]; then
    meson setup "$BUILD_DIR" . -Dprofile="$PROFILE"
fi
meson compile -C "$BUILD_DIR"
