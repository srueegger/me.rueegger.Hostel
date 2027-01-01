#!/usr/bin/env bash
# Builds the Flatpak on this machine and installs it for the current user
# (branch "devel", next to a published version). Needs the GNOME SDK and the
# Rust extension as user installations:
#   flatpak install --user flathub org.gnome.Sdk//51 \
#       org.freedesktop.Sdk.Extension.rust-stable//26.08
set -euo pipefail
source "$(dirname "$0")/common.sh"
mkdir -p "$FLATPAK_DIR"

flatpak-builder \
    --user \
    --force-clean \
    --disable-rofiles-fuse \
    --default-branch=devel \
    --install \
    --state-dir="$FLATPAK_DIR/state" \
    --repo="$FLATPAK_DIR/repo" \
    "$FLATPAK_DIR/build" \
    me.rueegger.Hostel.yml

echo ""
echo "Installed. Start it with: flatpak run --branch=devel me.rueegger.Hostel"
