#!/usr/bin/env bash
# Regenerates cargo-sources.json (the offline crate list for the Flatpak
# build) from Cargo.lock. Run it after every dependency change; CI builds the
# Flatpak offline and fails if a crate is missing.
set -euo pipefail
source "$(dirname "$0")/common.sh"

# Usage: scripts/sources.sh [virtiofsd]
if [ "${1:-}" = virtiofsd ]; then
    # After changing the version of virtiofsd in the Flatpak manifest
    url="$(grep -o 'https://static.crates.io/crates/virtiofsd/.*\.crate' me.rueegger.Hostel.yml)"
    folder="$(mktemp -d)"
    trap 'rm -rf "$folder"' EXIT
    curl -sSfL "$url" | tar xz -C "$folder" --strip-components=1
    python3 flatpak-cargo-generator.py "$folder/Cargo.lock" -o build-aux/flatpak/virtiofsd-sources.json
    echo "virtiofsd-sources.json updated."
    exit
fi

python3 flatpak-cargo-generator.py Cargo.lock -o cargo-sources.json
echo "cargo-sources.json updated."
