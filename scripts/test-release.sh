#!/usr/bin/env bash
# Tests scripts/release.sh on a copy of the repository: a release and a
# pre-release must leave every version in agreement (scripts/check-version.sh).
set -euo pipefail
cd "$(dirname "$0")/.."

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
tar --exclude=./target --exclude=./build --exclude=./.git --exclude=./.flatpak-builder -cf - . | tar -C "$work" -xf -

cd "$work"
major="$(cut -d. -f1 VERSION)"
for version in "$major.rc" "$major.0" "$major.1"; do
    scripts/release.sh "$version" "Test release $version" >/dev/null
    scripts/check-version.sh >/dev/null
    grep -q "<release version=\"$version\"" linux/data/me.rueegger.Hostel.metainfo.xml.in
done
grep -q '<release version="'"$major"'.rc" date="[0-9-]*" type="development">' linux/data/me.rueegger.Hostel.metainfo.xml.in
grep -q '^version = "'"$major"'.1.0"$' Cargo.toml
# Same version twice is refused
if scripts/release.sh "$major.1" "again" >/dev/null 2>&1; then
    echo "release.sh accepted the current version again" >&2
    exit 1
fi
echo "release.sh works."
