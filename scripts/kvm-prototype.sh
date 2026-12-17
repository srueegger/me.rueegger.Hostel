#!/usr/bin/env bash
# Starts the display prototype on the KVM test machine's desktop: boots an
# ISO from ~/Downloads in a temporary virtual machine and shows it.
# Usage: scripts/kvm-prototype.sh <iso file name in ~/Downloads>
set -euo pipefail
source "$(dirname "$0")/kvm-common.sh"
ISO="${1:?Usage: $0 <iso file name in ~/Downloads>}"

ssh "$KVM_HOST" "
    export XDG_RUNTIME_DIR=/run/user/\$(id -u)
    export WAYLAND_DISPLAY=wayland-0
    export DBUS_SESSION_BUS_ADDRESS=unix:path=\$XDG_RUNTIME_DIR/bus
    nohup flatpak run --filesystem=xdg-download:ro me.rueegger.Hostel \
        --prototype-vm \"\$HOME/Downloads/$ISO\" > /tmp/hostel-prototype.log 2>&1 &
    echo started
"
