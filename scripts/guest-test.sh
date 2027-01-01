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
#   share [folder]        share a folder below <folder>; without one, nothing
#                         ("share portal" goes through the document portal,
#                         like a folder from the file dialog)
#   share-read-only <folder>
#   virsh <arguments>     any virsh command, {} stands for the domain
# The machine is switched off at the end of the input; its disk stays in
# <folder>. Instead of an image, a .hostel package in <folder> starts as it is.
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
    [ -d "$1" ] && set -- "$1" "$2" "$3" direct
    [ -n "${4:-}" ] || document="$(flatpak document-export --app=me.rueegger.Hostel \
        --allow-read --allow-write "$1")"
    mkdir -p "$2/portal"
    shared="$(flatpak document-export --app=me.rueegger.Hostel \
        --allow-read --allow-write --allow-delete "$2/portal")"
    exec flatpak run --user --branch=devel --filesystem="$2" --cwd="$2" --command=bash \
        --env=PORTAL="/run/user/$(id -u)/doc/${shared#*/doc/}" me.rueegger.Hostel -c "$3" hostel "${document:+/run/user/$(id -u)/doc/${document#*/doc/}}${4:+$1}"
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
                share)
                    [ "$rest" = portal ] && export HOSTEL_TEST_FOLDER="$PORTAL" ||
                        export HOSTEL_TEST_FOLDER="${rest:+$PWD/$rest}"
                    hostel --test-share "$(ls -d "$PWD"/*.hostel | head -n 1)" ;;
                share-read-only) HOSTEL_TEST_READ_ONLY=1 HOSTEL_TEST_FOLDER="$PWD/$rest" hostel --test-share "$(ls -d "$PWD"/*.hostel | head -n 1)" ;;
                restore) hostel --test-restore "$(ls -d "$PWD"/*.hostel | head -n 1)" ;;
                "" | \#*) ;;
                *) echo "Unknown command: $command" >&2 ;;
            esac
        done
'
