#!/usr/bin/env bash
# Boots an installation image in the installed Flatpak (branch "devel"), with
# exactly the settings the assistant suggests, in a session of its own. Reads
# one command per line from stdin:
#   wait <seconds>        let the guest work
#   shot <name>           write <folder>/<name>.ppm
#   key <KEY_…> [KEY_…]   press keys together (virsh send-key names)
#   snapshot              take a snapshot like the snapshots dialog
#   restore               go back to the newest snapshot
#   tools                 insert the CD with the guest tools (Windows)
#   virsh <arguments>     any virsh command, {} stands for the domain
# The machine is switched off at the end of the input; its disk stays in
# <folder>.
# Usage: printf 'wait 60\nshot boot\n' | scripts/guest-test.sh <iso> <folder>
set -euo pipefail
# Before common.sh, which changes to the repository
ISO="$(realpath -e "${1:?Usage: $0 <iso> <folder>}")"
mkdir -p "${2:?Usage: $0 <iso> <folder>}"
FOLDER="$(realpath "$2")"
source "$(dirname "$0")/common.sh"

# The image comes from the document portal, as if chosen in the file dialog.
# shellcheck disable=SC2016
exec scripts/private-session.sh bash -c '
    document="$(flatpak document-export --app=me.rueegger.Hostel \
        --allow-read --allow-write "$1")"
    exec flatpak run --user --branch=devel --filesystem="$2" --cwd="$2" --command=bash \
        me.rueegger.Hostel -c "$3" hostel "/run/user/$(id -u)/doc/${document#*/doc/}"
' guest-test "$ISO" "$FOLDER" '
        out="$(hostel --test-guest "$1")" || exit 1
        echo "$out"
        d="${out##*domain=}"
        v() { virsh -q -c qemu:///session "$@"; }
        trap "v destroy $d > /dev/null 2>&1" EXIT
        while read -r command rest; do
            case "$command" in
                wait) sleep "$rest" ;;
                shot) v screenshot "$d" "$rest.ppm" > /dev/null && echo "shot $rest" ;;
                key) v send-key "$d" $rest > /dev/null ;;
                virsh) v ${rest//\{\}/$d} ;;
                snapshot) hostel --test-snapshot "$(ls -d "$PWD"/*.hostel | head -n 1)" ;;
                tools) hostel --test-tools "$(ls -d "$PWD"/*.hostel | head -n 1)" ;;
                restore) hostel --test-restore "$(ls -d "$PWD"/*.hostel | head -n 1)" ;;
                "" | \#*) ;;
                *) echo "Unknown command: $command" >&2 ;;
            esac
        done
'
