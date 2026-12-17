#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(dirname "$SCRIPT_DIR")"
VM_NAME="hostel-dev"
# The repository is mounted here inside the VM. Build directories live in the
# VM's own home (~/build, ~/build-release, ~/flatpak): the mount is slow and
# does not support everything build tools expect (e.g. atomic renames, sed -i).
VM_REPO="/home/ubuntu/hostel"
# Builds the Flatpak inside the VM and installs it there (user
# installation). On Apple Silicon this is an aarch64 test build; published
# builds (x86_64 and aarch64) come from .github/workflows/flatpak.yml.
multipass exec "$VM_NAME" -- bash -lc "
    set -euo pipefail
    cd '$VM_REPO'
    mkdir -p ~/flatpak

    flatpak-builder \\
        --user \\
        --force-clean \\
        --install \\
        --install-deps-from=flathub \\
        --disable-rofiles-fuse \\
        --state-dir=\$HOME/flatpak/state \\
        --repo=\$HOME/flatpak/repo \\
        \$HOME/flatpak/build \\
        me.rueegger.Hostel.yml

    echo ''
    echo 'Flatpak built and installed inside the VM (user installation).'
    echo 'Run it from a shell in the VM: flatpak run me.rueegger.Hostel'
"
