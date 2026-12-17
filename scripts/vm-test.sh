#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(dirname "$SCRIPT_DIR")"
VM_NAME="hostel-dev"
# The repository is mounted here inside the VM. Build directories live in the
# VM's own home (~/build, ~/build-release, ~/flatpak): the mount is slow and
# does not support everything build tools expect (e.g. atomic renames, sed -i).
VM_REPO="/home/ubuntu/hostel"
# Everything CI runs in its test job: unit and UI tests (under Xvfb), the
# check that the core stays toolkit-independent, Meson tests (desktop file,
# schema, metainfo) and AppStream validation.
multipass exec "$VM_NAME" -- bash -lc "
    set -euo pipefail
    cd '$VM_REPO'
    if [ ! -d ~/build ]; then
        meson setup ~/build .
    fi
    ./scripts/ci-test.sh ~/build
"
