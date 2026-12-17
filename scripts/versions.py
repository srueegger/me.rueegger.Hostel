"""Version helpers shared by release.sh and check-version.sh.

Hostel follows the GNOME scheme: MAJOR.MINOR (51.0, 51.1) and the
pre-releases MAJOR.alpha, MAJOR.beta, MAJOR.rc. Cargo needs SemVer.
"""

import re

VERSION_RE = re.compile(r"^(\d+)\.(\d+|alpha|beta|rc)$")


def read_version(path="VERSION"):
    with open(path, encoding="utf-8") as f:
        version = f.read().strip()
    if not VERSION_RE.match(version):
        raise SystemExit(f"Invalid version in {path}: {version!r}")
    return version


def cargo_version(version):
    """51.0 -> 51.0.0, 51.alpha -> 51.0.0-alpha."""
    major, minor = VERSION_RE.match(version).groups()
    if minor.isdigit():
        return f"{major}.{minor}.0"
    return f"{major}.0.0-{minor}"


def is_prerelease(version):
    return not VERSION_RE.match(version).group(2).isdigit()
