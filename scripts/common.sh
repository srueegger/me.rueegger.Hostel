# Shared settings of the local development scripts (build.sh, test.sh, run.sh,
# sources.sh, flatpak.sh): they run directly on a Linux machine with GNOME 51.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(dirname "$SCRIPT_DIR")"
# Flatpak build state stays outside the repository: it grows to several GB and
# would otherwise be copied into the build sandbox with the sources.
FLATPAK_DIR="${HOSTEL_FLATPAK_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/hostel-flatpak}"

if [ "$(uname -s)" != Linux ]; then
    echo "This script runs on Linux. On a Mac, use the scripts/vm-*.sh scripts." >&2
    exit 1
fi
cd "$REPO_DIR"
