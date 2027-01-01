#!/usr/bin/env bash
# Starts the debug build on this desktop, with the QEMU and libvirt of this
# machine. Guests are tested with the Flatpak instead (scripts/flatpak.sh),
# which brings its own.
# Usage: scripts/run.sh [hostel options]
#        scripts/run.sh --screenshot [seconds] [locale, e.g. de_CH.UTF-8]
# --screenshot starts it under Xvfb and writes screenshots/run.png.
set -euo pipefail
source "$(dirname "$0")/common.sh"
PREFIX="$REPO_DIR/build/prefix"

if [ ! -f build/run/build.ninja ]; then
    meson setup build/run . --prefix="$PREFIX"
fi
meson install -C build/run --quiet
export XDG_DATA_DIRS="$PREFIX/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
export GSETTINGS_SCHEMA_DIR="$PREFIX/share/glib-2.0/schemas"

if [ "${1:-}" != --screenshot ]; then
    exec "$PREFIX/bin/hostel" "$@"
fi

WAIT="${2:-6}"
LOCALE="${3:-en_US.UTF-8}"
mkdir -p screenshots
export GSETTINGS_BACKEND=memory GDK_BACKEND=x11
export LANGUAGE="${LOCALE%%_*}" LANG="$LOCALE" LC_ALL="$LOCALE"
env PREFIX="$PREFIX" WAIT="$WAIT" \
    scripts/private-session.sh xvfb-run -a -s '-screen 0 1100x800x24' bash -c '
        "$PREFIX/bin/hostel" &
        sleep "$WAIT"
        import -window root screenshots/run.png
        kill %1 || true
    '
echo "Screenshot: screenshots/run.png"
