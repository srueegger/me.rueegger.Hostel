#!/usr/bin/env bash
# Checks that every place carrying the version agrees with the file VERSION.
set -euo pipefail
cd "$(dirname "$0")/.."

python3 - <<'PYEOF'
import os
import re
import sys

sys.path.insert(0, "scripts")
from versions import cargo_version, read_version

version = read_version()
errors = []

def check(path, pattern, expected):
    if not os.path.exists(path):
        return
    with open(path, encoding="utf-8") as f:
        match = re.search(pattern, f.read(), flags=re.MULTILINE)
    found = match.group(1) if match else None
    if found != expected:
        errors.append(f"{path}: found {found!r}, expected {expected!r}")

check("Cargo.toml", r'^version = "([^"]+)"', cargo_version(version))
with open("Cargo.lock", encoding="utf-8") as f:
    # Packages without a source are those of this repository.
    own = re.findall(r'name = "([^"]+)"\nversion = "([^"]+)"\n(?!source)', f.read())
for name, found in own:
    if found != cargo_version(version):
        errors.append(f"Cargo.lock: {name} {found!r}, expected {cargo_version(version)!r}")
check("linux/data/me.rueegger.Hostel.metainfo.xml.in", r'<release version="([^"]+)"', version)
check("linux/po/de.po", r"Project-Id-Version: hostel ([^\\\n]+)", version)
check("macos/project.yml", r'^\s*MARKETING_VERSION: "([^"]+)"', version)

if errors:
    print("Version mismatch with VERSION (" + version + "):", file=sys.stderr)
    for error in errors:
        print("  " + error, file=sys.stderr)
    sys.exit(1)
print(f"Version {version} is consistent.")
PYEOF
