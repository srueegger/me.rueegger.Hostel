#!/usr/bin/env bash
# The full test suite on this machine, the same as in CI (scripts/ci-test.sh).
set -euo pipefail
source "$(dirname "$0")/common.sh"

if [ ! -f build/build.ninja ]; then
    meson setup build .
fi
scripts/ci-test.sh "$REPO_DIR/build"
