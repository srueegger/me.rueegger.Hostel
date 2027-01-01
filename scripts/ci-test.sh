#!/usr/bin/env bash
# The test suite, shared by scripts/test.sh, scripts/vm-test.sh
# and the GitHub workflow.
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
export LIBEXECDIR=/usr/local/libexec
export CARGO_TARGET_DIR="$BUILD_DIR/target"
# UI tests must not be skipped here.
export HOSTEL_REQUIRE_UI_TESTS=1

echo "== Version is the same everywhere"
scripts/check-version.sh
scripts/test-release.sh

echo "== Screenshots exist"
python3 scripts/check-screenshots.py

echo "== Website is complete"
python3 scripts/check-website.py

echo "== Formatting"
cargo fmt --all --check

echo "== Lints"
cargo clippy --workspace --all-targets --locked -- -D warnings

echo "== Unit and UI tests"
scripts/private-session.sh xvfb-run -a cargo test --workspace --locked

echo "== Domain XML is valid for libvirt"
for example in shared/schema/examples/*.json; do
    cargo run -q -p hostel-core --example domain_xml -- "$example" > "$BUILD_DIR/domain.xml"
    virt-xml-validate "$BUILD_DIR/domain.xml" domain > /dev/null || {
        echo "Invalid domain XML for $example" >&2
        exit 1
    }
done

echo "== osinfo-db detection"
# The distribution's osinfo-db is enough to check the detection against
# real data; the Flatpak ships its own.
if [ -d /usr/share/osinfo/os ]; then
    HOSTEL_OSINFO_DB=/usr/share/osinfo cargo test -q -p hostel-core --test osinfo_db --locked
fi

echo "== UEFI firmware selection"
# The rules Hostel uses to pick a firmware, against the distribution's
# descriptors (the same rules libvirt applies at start).
if [ -d /usr/share/qemu/firmware ]; then
    HOSTEL_FIRMWARE_DIR=/usr/share/qemu/firmware cargo test -q -p hostel-core --test firmware_dir --locked
fi

echo "== Boot logo is a BMP the firmware can show"
python3 - build-aux/flatpak/firmware/boot-logo.bmp <<'EOF'
import struct, sys
data = open(sys.argv[1], "rb").read()
magic, size = struct.unpack_from("<2sI", data)
width, height, _, depth, compression = struct.unpack_from("<iiHHI", data, 18)
assert magic == b"BM" and size == len(data), "not a complete BMP"
assert depth in (1, 4, 8, 24) and compression == 0, "edk2 reads uncompressed BMPs only"
assert 0 < width <= 640 and 0 < height <= 400, "too large for small guest screens"
EOF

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
