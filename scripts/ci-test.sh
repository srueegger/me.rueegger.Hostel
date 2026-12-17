#!/usr/bin/env bash
# The test suite, shared by scripts/vm-test.sh and the GitHub workflow.
# Usage: scripts/ci-test.sh <meson build dir>
set -euo pipefail

BUILD_DIR="${1:?Usage: $0 <meson build dir>}"
cd "$(dirname "$0")/.."

# src/config.rs reads these via env!(); normally Meson sets them.
export APP_ID=me.rueegger.Hostel
export HOSTEL_VERSION="$(cat VERSION)"
export GETTEXT_PACKAGE=hostel
export LOCALEDIR=/usr/local/share/locale
export PKGDATADIR=/usr/local/share/hostel
export CARGO_TARGET_DIR="$BUILD_DIR/target"
# UI tests must not be skipped here.
export HOSTEL_REQUIRE_UI_TESTS=1

echo "== Version is the same everywhere"
scripts/check-version.sh
scripts/test-release.sh

echo "== Formatting"
cargo fmt --all --check

echo "== Lints"
cargo clippy --workspace --all-targets --locked -- -D warnings

echo "== Unit and UI tests"
dbus-run-session -- xvfb-run -a cargo test --workspace --locked

echo "== Core stays toolkit-independent"
if cargo tree -p hostel-core -e normal --locked | grep -E -i '\b(glib|gio|gtk4?|libadwaita|gettext-rs|virt|uniffi)\b'; then
    echo "hostel-core depends on a toolkit, libvirt or UniFFI" >&2
    exit 1
fi

echo "== Meson build and tests"
meson compile -C "$BUILD_DIR"
meson test -C "$BUILD_DIR" --print-errorlogs

echo "== Translations are complete"
scripts/check-translations.sh "$BUILD_DIR"

echo "All tests passed."
