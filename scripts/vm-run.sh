#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(dirname "$SCRIPT_DIR")"
VM_NAME="hostel-dev"
# The repository is mounted here inside the VM. Build directories live in the
# VM's own home (~/build, ~/build-release, ~/flatpak): the mount is slow and
# does not support everything build tools expect (e.g. atomic renames, sed -i).
VM_REPO="/home/ubuntu/hostel"
# Installs the debug build into a prefix inside the VM, starts it under Xvfb
# (the VM has no graphical session), waits and saves a screenshot to
# screenshots/vm-run.png in the repository.
# Usage: scripts/vm-run.sh [seconds] [locale, e.g. de_CH.UTF-8]
WAIT="${1:-6}"
LOCALE="${2:-en_US.UTF-8}"
mkdir -p "$REPO_DIR/screenshots"

multipass exec "$VM_NAME" -- bash -lc "
    set -euo pipefail
    cd '$VM_REPO'
    if [ ! -d ~/build-run ]; then
        meson setup ~/build-run . --prefix=\$HOME/hostel-prefix
    fi
    meson install -C ~/build-run --quiet
    export XDG_DATA_DIRS=\$HOME/hostel-prefix/share:/usr/local/share:/usr/share
    export GSETTINGS_SCHEMA_DIR=\$HOME/hostel-prefix/share/glib-2.0/schemas
    export GSETTINGS_BACKEND=memory
    export LANGUAGE='${LOCALE%%_*}' LANG='$LOCALE' LC_ALL='$LOCALE'
    dbus-run-session -- xvfb-run -a -s '-screen 0 1100x800x24' bash -c '
        \$HOME/hostel-prefix/bin/hostel &
        sleep $WAIT
        import -window root /tmp/hostel-screenshot.png
        kill %1 || true
    '
    cp /tmp/hostel-screenshot.png screenshots/vm-run.png
"
echo "Screenshot: screenshots/vm-run.png"
