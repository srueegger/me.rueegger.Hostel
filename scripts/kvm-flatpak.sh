#!/usr/bin/env bash
# Builds the Flatpak on the KVM test machine (x86_64) with org.flatpak.Builder
# and installs it there for the user. Needs no root: the builder, the GNOME
# SDK and the Rust extension are user installations (install or update them
# with 'flatpak update --user'; --install-deps-from hangs updating the SDK
# from inside the builder sandbox).
set -euo pipefail
source "$(dirname "$0")/kvm-common.sh"

"$SCRIPT_DIR/kvm-sync.sh"
ssh "$KVM_HOST" "
    set -euo pipefail
    cd ~/$KVM_REPO
    mkdir -p ~/flatpak
    flatpak run org.flatpak.Builder \
        --user \
        --force-clean \
        --disable-rofiles-fuse \
        --install \
        --state-dir=\$HOME/flatpak/state \
        --repo=\$HOME/flatpak/repo \
        \$HOME/flatpak/build \
        me.rueegger.Hostel.yml
"
