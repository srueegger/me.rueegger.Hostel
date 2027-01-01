#!/usr/bin/env bash
# Regenerates cargo-sources.json (the offline crate list for the Flatpak
# build) from Cargo.lock. Run it after every dependency change; CI builds the
# Flatpak offline and fails if a crate is missing.
set -euo pipefail
source "$(dirname "$0")/common.sh"

python3 flatpak-cargo-generator.py Cargo.lock -o cargo-sources.json
echo "cargo-sources.json updated."
