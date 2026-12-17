#!/usr/bin/env bash
# Copies the working tree to the KVM test machine (no build output, no .git).
set -euo pipefail
source "$(dirname "$0")/kvm-common.sh"

rsync -a --delete \
    --exclude=/target --exclude=/build --exclude=/.git --exclude=/screenshots \
    --exclude=/.flatpak-builder --exclude=/_flatpak --exclude='__pycache__' \
    "$REPO_DIR/" "$KVM_HOST:$KVM_REPO/"
echo "Synced to $KVM_HOST:~/$KVM_REPO"
