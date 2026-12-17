#!/usr/bin/env bash
set -euo pipefail

# Release script for Hostel (me.rueegger.Hostel)
# Usage: scripts/release.sh <version> "<changelog description>"
# Examples: scripts/release.sh 51.0 "First release"
#           scripts/release.sh 51.beta "Virtual machine management"
#
# Versioning follows GNOME: MAJOR.MINOR, where MAJOR is the GNOME runtime
# (51 = GNOME 51) and MINOR counts releases within that cycle; pre-releases
# are MAJOR.alpha, MAJOR.beta and MAJOR.rc. The file VERSION is the only
# source; this script copies it to Cargo.toml (SemVer: 51.0.0, 51.0.0-beta),
# Cargo.lock, the po files, the metainfo and the macOS project.
# scripts/check-version.sh (run in CI) verifies that they agree.
#
# Runs on the macOS host (only python3 is needed). All edits are done by
# Python: 'sed -i' differs between GNU and BSD/macOS and fails on the
# repository mount inside the Multipass VM.

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"

if [[ $# -lt 2 || -z "$2" ]]; then
    echo "Usage: $0 <version> \"<changelog description>\"" >&2
    echo "Example: $0 51.0 \"First release\"" >&2
    exit 1
fi

cd "$REPO_ROOT"

python3 - "$1" "$2" "$(date +%Y-%m-%d)" <<'PYEOF'
import os
import re
import sys
from xml.sax.saxutils import escape

sys.path.insert(0, "scripts")
from versions import VERSION_RE, cargo_version, is_prerelease, read_version

version, description, date = sys.argv[1:4]
if not VERSION_RE.match(version):
    sys.exit("Error: version must be MAJOR.MINOR, MAJOR.alpha, MAJOR.beta or MAJOR.rc (e.g. 51.1)")
current = read_version()
if current == version:
    sys.exit(f"Error: {version} is already the current version")

print(f"Bumping version: {current} -> {version} ({date})")


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def write(path, content):
    with open(path, "w", encoding="utf-8") as f:
        f.write(content)
    print(f"  Updated {path}")


def replace_once(path, pattern, replacement):
    content, count = re.subn(pattern, replacement, read(path), count=1, flags=re.MULTILINE)
    if count != 1:
        sys.exit(f"Error: version pattern not found in {path}")
    write(path, content)


write("VERSION", version + "\n")

semver = cargo_version(version)
replace_once("Cargo.toml", r'^version = "[^"]+"', f'version = "{semver}"')

# Keep the workspace packages in Cargo.lock in step, so 'cargo test --locked'
# in CI does not fail on a stale lock file.
lock = read("Cargo.lock")
for package in ("hostel", "hostel-core", "hostel-ffi"):
    lock, count = re.subn(
        rf'(\[\[package\]\]\nname = "{package}"\nversion = ")[^"]+(")',
        rf"\g<1>{semver}\g<2>",
        lock,
        count=1,
    )
    if count != 1 and package != "hostel-ffi":
        sys.exit(f"Error: {package} package not found in Cargo.lock")
write("Cargo.lock", lock)

for lang in read("linux/po/LINGUAS").split():
    replace_once(
        f"linux/po/{lang}.po",
        r"Project-Id-Version: hostel [^\\\n]+",
        f"Project-Id-Version: hostel {version}",
    )

# macOS app: marketing version and a build number that grows with every
# release (Phase 5 adds the project).
path = "macos/project.yml"
if os.path.exists(path):
    content = read(path)
    build = re.search(r'^(\s*CURRENT_PROJECT_VERSION: ")([0-9]+)(")', content, flags=re.MULTILINE)
    if not build:
        sys.exit(f"Error: CURRENT_PROJECT_VERSION not found in {path}")
    content = content[: build.start(2)] + str(int(build.group(2)) + 1) + content[build.end(2):]
    write(path, content)
    replace_once(path, r'^(\s*MARKETING_VERSION: )"[^"]*"', rf'\g<1>"{version}"')

# Metainfo: prepend a new release; never touch older entries.
path = "linux/data/me.rueegger.Hostel.metainfo.xml.in"
content = read(path)
if f'<release version="{version}"' in content:
    sys.exit(f"Error: release {version} already exists in {path}")
marker = "<releases>"
index = content.find(marker)
if index == -1:
    sys.exit(f"Error: <releases> not found in {path}")
kind = ' type="development"' if is_prerelease(version) else ""
block = (
    f'\n    <release version="{version}" date="{date}"{kind}>\n'
    f"      <description>\n"
    f"        <p>{escape(description)}</p>\n"
    f"      </description>\n"
    f"    </release>"
)
index += len(marker)
write(path, content[:index] + block + content[index:])

print()
print(f"Done. Version {version}. Review with 'git diff', translate the new")
print("release notes in linux/po/*.po, then commit.")
PYEOF
